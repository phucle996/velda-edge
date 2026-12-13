package upstream

import (
	cryptotls "crypto/tls"
	"crypto/x509"
	"encoding/json"
	"encoding/pem"
	"fmt"
	"net"
	"strconv"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
	"github.com/phucle/velda-edge/control-plane/internal/platform/secretbox"
)

func cleanStringList(in []string, lower bool) []string {
	out := make([]string, 0, len(in))
	for _, s := range in {
		v := strings.TrimSpace(s)
		if lower {
			v = strings.ToLower(v)
		}
		if v != "" {
			out = append(out, v)
		}
	}
	return out
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Mode = strings.ToLower(strings.TrimSpace(req.Mode))
	if req.Mode != "endpoints" && req.Mode != "dns" {
		return errx.Validation("invalid_mode", "mode is required and must be 'endpoints' or 'dns'")
	}

	req.TransportProtocol = strings.ToLower(strings.TrimSpace(req.TransportProtocol))
	if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" && req.TransportProtocol != "quic" && req.TransportProtocol != "rdma" {
		return errx.Validation("invalid_transport", "transport_protocol is required and must be tcp, udp, quic, or rdma")
	}

	req.ApplicationProtocol = strings.ToLower(strings.TrimSpace(req.ApplicationProtocol))
	switch req.ApplicationProtocol {
	case "http1", "http2", "http3", "grpc", "raw":
	default:
		return errx.Validation("invalid_application", "application_protocol is required and must be http1, http2, http3, grpc, or raw")
	}

	switch req.ApplicationProtocol {
	case "http1", "http2":
		if req.TransportProtocol != "tcp" && req.TransportProtocol != "rdma" {
			return errx.Validation("protocol_mismatch", fmt.Sprintf("%s upstream requires tcp or rdma transport", req.ApplicationProtocol))
		}
	case "http3":
		if req.TransportProtocol != "quic" && req.TransportProtocol != "udp" {
			return errx.Validation("protocol_mismatch", "http3 upstream requires quic or udp transport")
		}
	case "grpc":
		if req.TransportProtocol != "tcp" && req.TransportProtocol != "quic" && req.TransportProtocol != "rdma" {
			return errx.Validation("protocol_mismatch", "grpc upstream requires tcp, quic, or rdma transport")
		}
	case "raw":
		if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" && req.TransportProtocol != "rdma" {
			return errx.Validation("protocol_mismatch", "raw upstream requires tcp, udp, or rdma transport")
		}
	}

	cleanStreaming := make([]string, 0, len(req.Streaming))
	seen := map[string]bool{}
	for _, s := range req.Streaming {
		v := strings.ToLower(strings.TrimSpace(s))
		if v != "client" && v != "server" {
			return errx.Validation("invalid_streaming", fmt.Sprintf("invalid streaming mode %q", s))
		}
		if req.ApplicationProtocol == "raw" {
			return errx.Validation("invalid_streaming", "raw upstream does not support L7 streaming")
		}
		if !seen[v] {
			seen[v] = true
			cleanStreaming = append(cleanStreaming, v)
		}
	}
	req.Streaming = cleanStreaming

	if req.Mode == "endpoints" {
		if len(req.Endpoints) == 0 {
			return errx.Validation("missing_endpoints", "endpoints mode requires at least one physical endpoint")
		}
		for i := range req.Endpoints {
			req.Endpoints[i].Address = strings.TrimSpace(req.Endpoints[i].Address)
			if req.Endpoints[i].Address == "" {
				return errx.Validation("invalid_endpoint", "endpoint address cannot be empty")
			}
			host, portStr, err := net.SplitHostPort(req.Endpoints[i].Address)
			if err != nil || net.ParseIP(host) == nil {
				return errx.Validation("invalid_endpoint", fmt.Sprintf("endpoint %q must be a numeric IP:PORT (use mode 'dns' for hostnames)", req.Endpoints[i].Address))
			}
			port, err := strconv.Atoi(portStr)
			if err != nil || port < 1 || port > 65535 {
				return errx.Validation("invalid_endpoint", fmt.Sprintf("endpoint %q port must be between 1 and 65535", req.Endpoints[i].Address))
			}
			if req.Endpoints[i].Weight == 0 {
				return errx.Validation("invalid_endpoint_weight", fmt.Sprintf("endpoint %q weight must be explicitly declared (> 0)", req.Endpoints[i].Address))
			}
		}
		req.Target = nil
		req.Resolver = nil
	} else {
		req.Endpoints = []Endpoint{}
		if len(req.Target) == 0 || string(req.Target) == "null" {
			return errx.Validation("missing_target", "dns mode requires explicit target { host, port }")
		}
		var target DnsTarget
		if err := json.Unmarshal(req.Target, &target); err != nil {
			return errx.Validation("invalid_target", "target must be valid JSON { host, port }")
		}
		target.Host = strings.TrimSpace(target.Host)
		if target.Host == "" || target.Port == 0 {
			return errx.Validation("invalid_target", "dns target requires non-empty host and port > 0")
		}
		req.Target, _ = json.Marshal(target)

		if len(req.Resolver) == 0 || string(req.Resolver) == "null" {
			return errx.Validation("missing_resolver", "dns mode requires explicit resolver { mode, nameservers, refresh_interval_ms }")
		}
		var res ResolverConfig
		if err := json.Unmarshal(req.Resolver, &res); err != nil {
			return errx.Validation("invalid_resolver", "resolver must be valid JSON")
		}
		res.Mode = strings.ToLower(strings.TrimSpace(res.Mode))
		if res.Mode != "system" && res.Mode != "custom" {
			return errx.Validation("invalid_resolver", "resolver.mode must be 'system' or 'custom'")
		}
		res.Nameservers = cleanStringList(res.Nameservers, false)
		if res.Mode == "custom" && len(res.Nameservers) == 0 {
			return errx.Validation("invalid_resolver", "resolver.nameservers is required when resolver.mode is 'custom'")
		}
		if res.RefreshIntervalMs == 0 {
			return errx.Validation("invalid_resolver", "resolver.refresh_interval_ms must be > 0")
		}
		req.Resolver, _ = json.Marshal(res)
	}

	if len(req.LoadBalancer) == 0 || string(req.LoadBalancer) == "null" {
		return errx.Validation("missing_lb", "load_balancer.algorithm must be explicitly declared")
	}
	var lb LoadBalancerConfig
	if err := json.Unmarshal(req.LoadBalancer, &lb); err != nil {
		return errx.Validation("invalid_lb", "load_balancer must be valid JSON")
	}
	lb.Algorithm = strings.ToLower(strings.TrimSpace(lb.Algorithm))
	if !ValidAlgorithms[lb.Algorithm] {
		return errx.Validation("invalid_lb_algorithm", fmt.Sprintf("unsupported load_balancer algorithm %q", lb.Algorithm))
	}
	req.LoadBalancer, _ = json.Marshal(lb)

	if len(req.Timeouts) == 0 || string(req.Timeouts) == "null" {
		return errx.Validation("missing_timeouts", "timeouts { connect_ms, idle_ms, request_ms } must be explicitly declared")
	}
	var to TimeoutsConfig
	if err := json.Unmarshal(req.Timeouts, &to); err != nil || to.ConnectMs == 0 || to.IdleMs == 0 || to.RequestMs == 0 {
		return errx.Validation("invalid_timeouts", "timeouts.connect_ms, timeouts.idle_ms, and timeouts.request_ms are all mandatory and must be > 0")
	}
	req.Timeouts, _ = json.Marshal(to)

	if len(req.Pool) == 0 || string(req.Pool) == "null" {
		return errx.Validation("missing_pool", "pool configuration must be explicitly declared in full")
	}
	var pool PoolConfig
	if err := json.Unmarshal(req.Pool, &pool); err != nil ||
		pool.ConcurrencyShards == 0 || pool.MaxIdlePerKey == 0 || pool.MaxConcurrentStreams == 0 ||
		pool.IdleTimeoutMs == 0 || pool.MaxLifetimeMs == 0 {
		return errx.Validation("invalid_pool", "all pool numeric fields (concurrency_shards, max_idle_per_key, max_concurrent_streams, idle_timeout_ms, max_lifetime_ms) are mandatory and must be > 0")
	}
	req.Pool, _ = json.Marshal(pool)

	if req.ApplicationProtocol == "raw" {
		req.Buffer = nil
	} else {
		if len(req.Buffer) == 0 || string(req.Buffer) == "null" {
			return errx.Validation("missing_buffer", "buffer configuration must be explicitly declared in full for L7 upstreams")
		}
		var buf BufferConfig
		if err := json.Unmarshal(req.Buffer, &buf); err != nil ||
			buf.ProxyBufferSize == 0 || buf.ClientBodyBufferSize == 0 || buf.MaxBodySize == 0 ||
			buf.ProxyBuffersCount == 0 || buf.ProxyBuffersSize == 0 {
			return errx.Validation("invalid_buffer", "all buffer numeric fields (proxy_buffer_size, client_body_buffer_size, max_body_size, proxy_buffers_count, proxy_buffers_size) are mandatory and must be > 0")
		}
		req.Buffer, _ = json.Marshal(buf)
	}

	if len(req.HealthCheck) == 0 || string(req.HealthCheck) == "null" {
		return errx.Validation("missing_health_check", "health_check { passive, active } must be explicitly declared in full")
	}
	var hc HealthCheckConfig
	if err := json.Unmarshal(req.HealthCheck, &hc); err != nil {
		return errx.Validation("invalid_health_check", "health_check must be valid JSON")
	}
	if hc.Passive == nil || hc.Active == nil {
		return errx.Validation("invalid_health_check", "both health_check.passive and health_check.active must be explicitly declared")
	}
	if hc.Passive.MaxConsecutiveFailures == 0 || hc.Passive.CooldownMs == 0 {
		return errx.Validation("invalid_health_check", "health_check.passive.max_consecutive_failures and cooldown_ms must be > 0")
	}
	hc.Active.CheckType = strings.ToLower(strings.TrimSpace(hc.Active.CheckType))
	if hc.Active.CheckType != "http" && hc.Active.CheckType != "tcp" {
		return errx.Validation("invalid_health_check", "health_check.active.check_type must be 'http' or 'tcp'")
	}
	if hc.Active.IntervalMs == 0 || hc.Active.TimeoutMs == 0 || hc.Active.UnhealthyThreshold == 0 || hc.Active.HealthyThreshold == 0 {
		return errx.Validation("invalid_health_check", "health_check.active interval_ms, timeout_ms, unhealthy_threshold, and healthy_threshold must be > 0")
	}
	if hc.Active.CheckType == "http" {
		hc.Active.Path = strings.TrimSpace(hc.Active.Path)
		if !strings.HasPrefix(hc.Active.Path, "/") {
			return errx.Validation("invalid_health_check", "health_check.active.path must start with '/' for http health checks")
		}
		if len(hc.Active.ExpectedStatuses) == 0 {
			return errx.Validation("invalid_health_check", "health_check.active.expected_statuses must be non-empty for http health checks")
		}
		for _, code := range hc.Active.ExpectedStatuses {
			if code < 100 || code > 599 {
				return errx.Validation("invalid_health_check", fmt.Sprintf("invalid HTTP status %d in health_check.active.expected_statuses", code))
			}
		}
	} else {
		hc.Active.Path = ""
		hc.Active.ExpectedStatuses = nil
	}
	req.HealthCheck, _ = json.Marshal(hc)

	if len(req.TLS) > 0 && string(req.TLS) != "null" {
		var tlsCfg UpstreamTLSConfig
		if err := json.Unmarshal(req.TLS, &tlsCfg); err != nil {
			return errx.Validation("invalid_tls", "tls must be valid JSON")
		}
		tlsCfg.CAPEM = strings.TrimSpace(tlsCfg.CAPEM)
		tlsCfg.ClientCertPEM = strings.TrimSpace(tlsCfg.ClientCertPEM)
		tlsCfg.ClientKeyPEM = strings.TrimSpace(tlsCfg.ClientKeyPEM)
		if tlsCfg.CAPEM != "" {
			pool := x509.NewCertPool()
			if !pool.AppendCertsFromPEM([]byte(tlsCfg.CAPEM)) {
				return errx.Validation("invalid_tls", "tls.ca_pem contains no valid PEM certificate")
			}
		}
		if (tlsCfg.ClientCertPEM != "") != (tlsCfg.ClientKeyPEM != "") {
			return errx.Validation("invalid_tls", "tls.client_cert_pem and tls.client_key_pem must both be provided for mTLS")
		}
		if tlsCfg.ClientCertPEM != "" {
			block, _ := pem.Decode([]byte(tlsCfg.ClientCertPEM))
			if block == nil {
				return errx.Validation("invalid_tls", "tls.client_cert_pem is not valid PEM")
			}
			cert, err := x509.ParseCertificate(block.Bytes)
			if err != nil {
				return errx.Validation("invalid_tls", fmt.Sprintf("tls.client_cert_pem invalid x509 certificate: %v", err))
			}
			if len(cert.DNSNames) == 0 && strings.TrimSpace(cert.Subject.CommonName) == "" {
				return errx.Validation("invalid_tls", "tls.client_cert_pem must contain a DNS SAN or Common Name")
			}
			if !secretbox.IsSealed(tlsCfg.ClientKeyPEM) && tlsCfg.ClientKeyPEM != secretbox.Mask {
				if _, err := cryptotls.X509KeyPair([]byte(tlsCfg.ClientCertPEM), []byte(tlsCfg.ClientKeyPEM)); err != nil {
					return errx.Validation("invalid_tls", fmt.Sprintf("tls.client_cert_pem/client_key_pem mismatch or invalid: %v", err))
				}
			}
		}
		tlsCfg.SNI = cleanStringList(tlsCfg.SNI, true)
		if len(tlsCfg.SNI) == 0 {
			return errx.Validation("invalid_tls", "tls.sni must declare at least one SNI hostname")
		}
		tlsCfg.Versions = cleanStringList(tlsCfg.Versions, true)
		if len(tlsCfg.Versions) == 0 {
			return errx.Validation("invalid_tls", "tls.versions must declare at least one TLS version ('tls1.2' or 'tls1.3')")
		}
		for _, v := range tlsCfg.Versions {
			if v != "tls1.2" && v != "tls1.3" {
				return errx.Validation("invalid_tls", fmt.Sprintf("unsupported tls version %q (expected tls1.2 or tls1.3)", v))
			}
		}
		tlsCfg.ALPN = cleanStringList(tlsCfg.ALPN, true)
		if len(tlsCfg.ALPN) == 0 {
			return errx.Validation("invalid_tls", "tls.alpn must declare at least one ALPN protocol")
		}
		req.TLS, _ = json.Marshal(tlsCfg)
	} else {
		req.TLS = nil
	}

	return nil
}
