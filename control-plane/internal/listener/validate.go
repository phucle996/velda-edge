package listener

import (
	"encoding/json"
	"fmt"
	"math"
	"net"
	"strconv"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/errx"
)

func validateAltSvc(a *AltSvcConfig) error {
	if a == nil {
		return nil
	}
	if a.Port == 0 || a.MaxAge == 0 {
		return errx.Validation("invalid_alt_svc", "alt_svc.port and alt_svc.max_age must be > 0")
	}
	return nil
}

func validateHttp1(c *Http1Config) error {
	if c == nil {
		return errx.Validation("missing_http1_config", "protocol_config.http1 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxKeepaliveRequests == 0 ||
		c.HeaderReadTimeoutMs == 0 || c.ClientBodyBufferSize == 0 || c.InitialBufferCap == 0 || c.ShrinkThreshold == 0 {
		return errx.Validation("invalid_http1_config", "all protocol_config.http1 numeric fields are mandatory and must be > 0")
	}
	return validateAltSvc(c.AltSvc)
}

func validateHttp2(c *Http2Config) error {
	if c == nil {
		return errx.Validation("missing_http2_config", "protocol_config.http2 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxConcurrentStreams == 0 ||
		c.MaxConsecutiveResets == 0 || c.MaxPendingControlFrames == 0 || c.MaxContinuationFrames == 0 ||
		c.MaxSendBufferSize == 0 || c.MaxRequestsPerConnection == 0 || c.MaxConnectionDurationSecs == 0 {
		return errx.Validation("invalid_http2_config", "all protocol_config.http2 numeric fields are mandatory and must be > 0")
	}
	if c.InitialConnWindowSize < 65535 || c.InitialStreamWindowSize < 65535 {
		return errx.Validation("invalid_http2_window", "http2 initial_connection_window_size and initial_stream_window_size must be >= 65535")
	}
	if c.MaxFrameSize < 16384 || c.MaxFrameSize > 16777215 {
		return errx.Validation("invalid_http2_frame", "http2 max_frame_size must be between 16384 and 16777215")
	}
	return validateAltSvc(c.AltSvc)
}

func validateHttp3(c *Http3Config) error {
	if c == nil {
		return errx.Validation("missing_http3_config", "protocol_config.http3 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 ||
		c.MaxConcurrentStreams == 0 || c.MaxConcurrentUniStreams == 0 || c.MaxQpackTableCapacity == 0 {
		return errx.Validation("invalid_http3_config", "all protocol_config.http3 numeric fields are mandatory and must be > 0")
	}
	return nil
}

func validateGrpc(c *GrpcConfig) error {
	if c == nil {
		return errx.Validation("missing_grpc_config", "protocol_config.grpc must be explicitly declared")
	}
	if c.MaxMessageSize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxConcurrentStreams == 0 ||
		c.KeepalivePingIntervalMs == 0 || c.KeepalivePingTimeoutMs == 0 || c.MaxCallDurationMs == 0 {
		return errx.Validation("invalid_grpc_config", "all protocol_config.grpc numeric fields are mandatory and must be > 0")
	}
	return nil
}

func validateRaw(c *RawConfig) error {
	if c == nil {
		return errx.Validation("missing_raw_config", "protocol_config.raw must be explicitly declared")
	}
	if c.CopyBufferSize == 0 || c.IdleTimeoutMs == 0 {
		return errx.Validation("invalid_raw_config", "protocol_config.raw copy_buffer_size and idle_timeout_ms are mandatory and must be > 0")
	}
	return nil
}

func validateAi(c *AiConfig) error {
	if c == nil {
		return errx.Validation("missing_ai_config", "protocol_config.ai must be explicitly declared")
	}
	c.QuotaETPID = strings.TrimSpace(c.QuotaETPID)
	if c.QuotaETPID == "" {
		return errx.Validation("missing_quota_etp", "protocol_config.ai.quota_etp_id is mandatory (local-only mode is forbidden)")
	}
	if c.MaxBodyBytes == 0 {
		c.MaxBodyBytes = 4 * 1024 * 1024
	}
	if c.MaxBodyBytes > 16*1024*1024 {
		return errx.Validation("invalid_ai_body_limit", "protocol_config.ai.max_body_bytes must be <= 16777216 (16 MiB)")
	}
	if c.IdleTimeoutMs == 0 {
		c.IdleTimeoutMs = 60000
	}
	if c.ModelMappings == nil {
		c.ModelMappings = []AiModelMapping{}
	}
	seen := make(map[string]bool, len(c.ModelMappings))
	clean := make([]AiModelMapping, 0, len(c.ModelMappings))
	for _, m := range c.ModelMappings {
		model := strings.TrimSpace(m.Model)
		uid := strings.TrimSpace(m.LlmUpstreamID)
		if model == "" || uid == "" {
			return errx.Validation("invalid_model_mapping", "each ai model_mapping requires non-empty 'model' and 'llm_upstream_id'")
		}
		if seen[model] {
			return errx.Validation("duplicate_model_mapping", fmt.Sprintf("duplicate model mapping %q on AI listener", model))
		}
		seen[model] = true
		clean = append(clean, AiModelMapping{Model: model, LlmUpstreamID: uid})
	}
	c.ModelMappings = clean
	if c.Guardrail != nil {
		action := strings.ToLower(strings.TrimSpace(c.Guardrail.Action))
		if action == "" {
			action = "block"
		}
		if action != "block" && action != "redact" {
			return errx.Validation("invalid_guardrail_action", "protocol_config.ai.guardrail.action must be 'block' or 'redact'")
		}
		c.Guardrail.Action = action
		seenTerms := make(map[string]bool, len(c.Guardrail.BlockedTerms))
		cleanTerms := make([]string, 0, len(c.Guardrail.BlockedTerms))
		for _, raw := range c.Guardrail.BlockedTerms {
			t := strings.TrimSpace(raw)
			if t == "" {
				continue
			}
			if len(t) > 256 {
				return errx.Validation("invalid_guardrail_term", "each guardrail blocked_term must be <= 256 bytes")
			}
			low := strings.ToLower(t)
			if !seenTerms[low] {
				seenTerms[low] = true
				cleanTerms = append(cleanTerms, t)
			}
		}
		if len(cleanTerms) > 256 {
			return errx.Validation("too_many_guardrail_terms", "guardrail blocked_terms must contain <= 256 entries")
		}
		c.Guardrail.BlockedTerms = cleanTerms
	}
	if c.Cache != nil && c.Cache.Enabled {
		if c.Cache.L1MaxBytes == 0 {
			c.Cache.L1MaxBytes = 64 * 1024 * 1024
		}
		if c.Cache.L1MaxBytes < 1024*1024 || c.Cache.L1MaxBytes > 1024*1024*1024 {
			return errx.Validation("invalid_cache_size", "protocol_config.ai.cache.l1_max_bytes must be between 1 MiB and 1 GiB")
		}
		if c.Cache.TTLSecs == 0 {
			c.Cache.TTLSecs = 300
		}
		if c.Cache.TTLSecs > 86400 {
			return errx.Validation("invalid_cache_ttl", "protocol_config.ai.cache.ttl_secs must be <= 86400")
		}
		if c.Cache.SimilarityThreshold == 0 {
			c.Cache.SimilarityThreshold = 0.92
		}
		if math.IsNaN(c.Cache.SimilarityThreshold) || c.Cache.SimilarityThreshold < 0.80 || c.Cache.SimilarityThreshold > 0.9999 {
			return errx.Validation("invalid_cache_threshold", "protocol_config.ai.cache.similarity_threshold must be between 0.80 and 0.9999")
		}
		if c.Cache.MaxL2Candidates == 0 {
			c.Cache.MaxL2Candidates = 128
		}
		if c.Cache.MaxL2Candidates < 8 || c.Cache.MaxL2Candidates > 1024 {
			return errx.Validation("invalid_cache_candidates", "protocol_config.ai.cache.max_l2_candidates must be between 8 and 1024")
		}
		c.Cache.EmbeddingUpstreamID = strings.TrimSpace(c.Cache.EmbeddingUpstreamID)
		c.Cache.EmbeddingModel = strings.TrimSpace(c.Cache.EmbeddingModel)
		c.Cache.VectorETPID = strings.TrimSpace(c.Cache.VectorETPID)
		if c.Cache.SemanticEnabled && (c.Cache.EmbeddingUpstreamID == "" || c.Cache.EmbeddingModel == "") {
			return errx.Validation("missing_embedding_config", "semantic cache requires non-empty embedding_upstream_id and embedding_model")
		}
	}
	return nil
}

func AddressesOverlap(a, b string) bool {
	hostA, portA, errA := net.SplitHostPort(strings.TrimSpace(a))
	hostB, portB, errB := net.SplitHostPort(strings.TrimSpace(b))
	if errA != nil || errB != nil || portA != portB {
		return false
	}
	ipA := net.ParseIP(hostA)
	ipB := net.ParseIP(hostB)
	if ipA == nil || ipB == nil {
		return strings.EqualFold(hostA, hostB)
	}
	if ipA.Equal(ipB) {
		return true
	}
	isV4A, isV4B := ipA.To4() != nil, ipB.To4() != nil
	if isV4A == isV4B {
		return ipA.IsUnspecified() || ipB.IsUnspecified()
	}
	return (ipA.IsUnspecified() && !isV4A) || (ipB.IsUnspecified() && !isV4B)
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := errx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Address = strings.TrimSpace(req.Address)
	host, portStr, err := net.SplitHostPort(req.Address)
	if err != nil {
		return errx.Validation("invalid_address", fmt.Sprintf("invalid IP:PORT %q: %v", req.Address, err))
	}
	if net.ParseIP(host) == nil {
		return errx.Validation("invalid_address", fmt.Sprintf("listener address %q must use a numeric IP (not hostname %q)", req.Address, host))
	}
	port, err := strconv.Atoi(portStr)
	if err != nil || port < 1 || port > 65535 {
		return errx.Validation("invalid_address", fmt.Sprintf("listener port %q must be between 1 and 65535", portStr))
	}

	req.TransportProtocol = strings.ToLower(strings.TrimSpace(req.TransportProtocol))
	if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" {
		return errx.Validation("invalid_transport", "transport_protocol is required and must be 'tcp' or 'udp'")
	}

	req.ApplicationProtocol = strings.ToLower(strings.TrimSpace(req.ApplicationProtocol))
	switch req.ApplicationProtocol {
	case "http", "grpc", "raw", "etp", "ai":
	default:
		return errx.Validation("invalid_application", "application_protocol is required and must be a protocol family: http, grpc, raw, etp, or ai")
	}

	if req.ApplicationProtocol == "etp" && req.TransportProtocol != "tcp" {
		return errx.Validation("invalid_transport", "etp listener requires transport_protocol = 'tcp'")
	}

	if req.TransportProtocol == "udp" && (req.ApplicationProtocol == "http" || req.ApplicationProtocol == "grpc" || req.ApplicationProtocol == "ai") && !req.TLSEnabled {
		return errx.Validation("missing_tls", fmt.Sprintf("udp/%s listener requires tls_enabled = true (QUIC mandates TLS 1.3)", req.ApplicationProtocol))
	}

	cleanStreaming := make([]string, 0, len(req.Streaming))
	seen := map[string]bool{}
	for _, s := range req.Streaming {
		v := strings.ToLower(strings.TrimSpace(s))
		if v != "client" && v != "server" {
			return errx.Validation("invalid_streaming", fmt.Sprintf("invalid streaming mode %q (expected client or server)", s))
		}
		if req.ApplicationProtocol == "raw" || req.ApplicationProtocol == "etp" || req.ApplicationProtocol == "ai" {
			return errx.Validation("invalid_streaming", req.ApplicationProtocol+" listener does not support L7 streaming flags")
		}
		if !seen[v] {
			seen[v] = true
			cleanStreaming = append(cleanStreaming, v)
		}
	}
	req.Streaming = cleanStreaming

	if req.ApplicationProtocol == "raw" || req.ApplicationProtocol == "etp" || req.ApplicationProtocol == "ai" {
		req.TelemetrySampling = nil
	} else {
		if len(req.TelemetrySampling) == 0 || string(req.TelemetrySampling) == "null" {
			return errx.Validation("missing_telemetry_sampling", "telemetry_sampling.rate must be explicitly declared (0.0 .. 1.0)")
		}
		var ts TelemetrySamplingConfig
		if err := json.Unmarshal(req.TelemetrySampling, &ts); err != nil {
			return errx.Validation("invalid_telemetry_sampling", "telemetry_sampling must be valid JSON with numeric 'rate'")
		}
		if math.IsNaN(ts.Rate) || math.IsInf(ts.Rate, 0) || ts.Rate < 0.0 || ts.Rate > 1.0 {
			return errx.Validation("invalid_telemetry_sampling", "telemetry_sampling.rate must be between 0.0 and 1.0")
		}
		req.TelemetrySampling, _ = json.Marshal(ts)
	}

	if len(req.ProtocolConfig) == 0 || string(req.ProtocolConfig) == "null" {
		return errx.Validation("missing_protocol_config", "protocol_config must be explicitly declared in full")
	}
	var pc ProtocolConfig
	if err := json.Unmarshal(req.ProtocolConfig, &pc); err != nil {
		return errx.Validation("invalid_protocol_config", fmt.Sprintf("invalid protocol_config JSON: %v", err))
	}

	var normalized ProtocolConfig
	switch req.ApplicationProtocol {
	case "http":
		if req.TransportProtocol == "udp" {
			if err := validateHttp3(pc.Http3); err != nil {
				return err
			}
			normalized = ProtocolConfig{Http3: pc.Http3}
		} else {
			if err := validateHttp1(pc.Http1); err != nil {
				return err
			}
			if err := validateHttp2(pc.Http2); err != nil {
				return err
			}
			normalized = ProtocolConfig{Http1: pc.Http1, Http2: pc.Http2}
		}
	case "grpc":
		if err := validateGrpc(pc.Grpc); err != nil {
			return err
		}
		normalized = ProtocolConfig{Grpc: pc.Grpc}
	case "raw", "etp":
		if err := validateRaw(pc.Raw); err != nil {
			return err
		}
		normalized = ProtocolConfig{Raw: pc.Raw}
	case "ai":
		if err := validateAi(pc.Ai); err != nil {
			return err
		}
		normalized = ProtocolConfig{Ai: pc.Ai}
	}
	req.ProtocolConfig, _ = json.Marshal(normalized)

	if len(req.XDP) == 0 || string(req.XDP) == "null" {
		req.XDP = nil
	} else {
		var xdp XdpConfig
		if err := json.Unmarshal(req.XDP, &xdp); err != nil {
			return errx.Validation("invalid_xdp", fmt.Sprintf("invalid xdp JSON: %v", err))
		}
		xdp.Interface = strings.TrimSpace(xdp.Interface)
		if xdp.Interface == "" {
			return errx.Validation("invalid_xdp", "xdp.interface is required")
		}
		xdp.Engine = strings.ToLower(strings.TrimSpace(xdp.Engine))
		if xdp.Engine == "" {
			xdp.Engine = "pass_filter"
		}
		switch xdp.Engine {
		case "pass_filter":
		case "af_xdp":
			if req.TransportProtocol != "udp" {
				return errx.Validation("invalid_xdp", "xdp.engine 'af_xdp' requires UDP transport")
			}
		default:
			return errx.Validation("invalid_xdp", "xdp.engine must be 'pass_filter' or 'af_xdp'")
		}
		xdp.AttachMode = strings.ToLower(strings.TrimSpace(xdp.AttachMode))
		if xdp.AttachMode == "" {
			xdp.AttachMode = "drv"
		}
		if xdp.AttachMode != "skb" && xdp.AttachMode != "drv" && xdp.AttachMode != "hw" {
			return errx.Validation("invalid_xdp", "xdp.attach_mode must be 'skb', 'drv', or 'hw'")
		}
		if xdp.ZeroCopy && xdp.AttachMode == "skb" {
			return errx.Validation("invalid_xdp", "xdp.zero_copy cannot be enabled with attach_mode 'skb'")
		}
		if xdp.FrameCount != 0 && (xdp.FrameCount < 64 || (xdp.FrameCount&(xdp.FrameCount-1)) != 0) {
			return errx.Validation("invalid_xdp", "xdp.frame_count must be a power of two >= 64")
		}
		if len(xdp.DropIPv4) > 0 {
			cleanIPs := make([]string, 0, len(xdp.DropIPv4))
			seenIP := map[string]bool{}
			for _, rawIP := range xdp.DropIPv4 {
				trimmed := strings.TrimSpace(rawIP)
				if trimmed == "" {
					continue
				}
				parsed := net.ParseIP(trimmed)
				if parsed == nil || parsed.To4() == nil {
					return errx.Validation("invalid_xdp", fmt.Sprintf("xdp.drop_ipv4 contains invalid IPv4 address %q", rawIP))
				}
				canon := parsed.To4().String()
				if !seenIP[canon] {
					seenIP[canon] = true
					cleanIPs = append(cleanIPs, canon)
				}
			}
			xdp.DropIPv4 = cleanIPs
		}
		if xdp.Engine != "pass_filter" {
			xdp.DropIPv4 = nil
		}
		if xdp.Engine != "af_xdp" {
			xdp.ZeroCopy = false
			xdp.FrameCount = 0
		}
		req.XDP, _ = json.Marshal(xdp)
	}
	return nil
}
