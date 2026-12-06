package listener

import (
	"encoding/json"
	"fmt"
	"math"
	"net"
	"strings"

	"github.com/phucle/velda-edge/control-plane/internal/platform/httpx"
)

func validateAltSvc(a *AltSvcConfig) error {
	if a == nil {
		return nil
	}
	if a.Port == 0 || a.MaxAge == 0 {
		return httpx.Validation("invalid_alt_svc", "alt_svc.port and alt_svc.max_age must be > 0")
	}
	return nil
}

func validateHttp1(c *Http1Config) error {
	if c == nil {
		return httpx.Validation("missing_http1_config", "protocol_config.http1 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxKeepaliveRequests == 0 ||
		c.HeaderReadTimeoutMs == 0 || c.ClientBodyBufferSize == 0 || c.InitialBufferCap == 0 || c.ShrinkThreshold == 0 {
		return httpx.Validation("invalid_http1_config", "all protocol_config.http1 numeric fields are mandatory and must be > 0")
	}
	return validateAltSvc(c.AltSvc)
}

func validateHttp2(c *Http2Config) error {
	if c == nil {
		return httpx.Validation("missing_http2_config", "protocol_config.http2 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxConcurrentStreams == 0 ||
		c.MaxConsecutiveResets == 0 || c.MaxPendingControlFrames == 0 || c.MaxContinuationFrames == 0 ||
		c.MaxSendBufferSize == 0 || c.MaxRequestsPerConnection == 0 || c.MaxConnectionDurationSecs == 0 {
		return httpx.Validation("invalid_http2_config", "all protocol_config.http2 numeric fields are mandatory and must be > 0")
	}
	if c.InitialConnWindowSize < 65535 || c.InitialStreamWindowSize < 65535 {
		return httpx.Validation("invalid_http2_window", "http2 initial_connection_window_size and initial_stream_window_size must be >= 65535")
	}
	if c.MaxFrameSize < 16384 || c.MaxFrameSize > 16777215 {
		return httpx.Validation("invalid_http2_frame", "http2 max_frame_size must be between 16384 and 16777215")
	}
	return validateAltSvc(c.AltSvc)
}

func validateHttp3(c *Http3Config) error {
	if c == nil {
		return httpx.Validation("missing_http3_config", "protocol_config.http3 must be explicitly declared")
	}
	if c.MaxBodySize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 ||
		c.MaxConcurrentStreams == 0 || c.MaxConcurrentUniStreams == 0 || c.MaxQpackTableCapacity == 0 {
		return httpx.Validation("invalid_http3_config", "all protocol_config.http3 numeric fields are mandatory and must be > 0")
	}
	return nil
}

func validateGrpc(c *GrpcConfig) error {
	if c == nil {
		return httpx.Validation("missing_grpc_config", "protocol_config.grpc must be explicitly declared")
	}
	if c.MaxMessageSize == 0 || c.MaxHeaderSize == 0 || c.IdleTimeoutMs == 0 || c.MaxConcurrentStreams == 0 ||
		c.KeepalivePingIntervalMs == 0 || c.KeepalivePingTimeoutMs == 0 || c.MaxCallDurationMs == 0 {
		return httpx.Validation("invalid_grpc_config", "all protocol_config.grpc numeric fields are mandatory and must be > 0")
	}
	return nil
}

func validateRaw(c *RawConfig) error {
	if c == nil {
		return httpx.Validation("missing_raw_config", "protocol_config.raw must be explicitly declared")
	}
	if c.CopyBufferSize == 0 || c.IdleTimeoutMs == 0 {
		return httpx.Validation("invalid_raw_config", "protocol_config.raw copy_buffer_size and idle_timeout_ms are mandatory and must be > 0")
	}
	return nil
}

func ValidateAndNormalize(id string, req *UpsertRequest) error {
	if err := httpx.ValidateSlugID(id); err != nil {
		return err
	}
	req.Address = strings.TrimSpace(req.Address)
	if _, _, err := net.SplitHostPort(req.Address); err != nil {
		return httpx.Validation("invalid_address", fmt.Sprintf("invalid host:port %q: %v", req.Address, err))
	}

	req.TransportProtocol = strings.ToLower(strings.TrimSpace(req.TransportProtocol))
	if req.TransportProtocol != "tcp" && req.TransportProtocol != "udp" {
		return httpx.Validation("invalid_transport", "transport_protocol is required and must be 'tcp' or 'udp'")
	}

	req.ApplicationProtocol = strings.ToLower(strings.TrimSpace(req.ApplicationProtocol))
	switch req.ApplicationProtocol {
	case "http", "http1", "http2", "http3", "grpc", "raw":
	default:
		return httpx.Validation("invalid_application", "application_protocol is required and must be http, http1, http2, http3, grpc, or raw")
	}

	if req.ApplicationProtocol == "http3" && req.TransportProtocol != "udp" {
		return httpx.Validation("protocol_mismatch", "http3 listener requires udp transport")
	}
	if (req.ApplicationProtocol == "http" || req.ApplicationProtocol == "http1" ||
		req.ApplicationProtocol == "http2" || req.ApplicationProtocol == "grpc") &&
		req.TransportProtocol != "tcp" {
		return httpx.Validation("protocol_mismatch", fmt.Sprintf("%s listener requires tcp transport", req.ApplicationProtocol))
	}

	cleanStreaming := make([]string, 0, len(req.Streaming))
	seen := map[string]bool{}
	for _, s := range req.Streaming {
		v := strings.ToLower(strings.TrimSpace(s))
		if v != "client" && v != "server" {
			return httpx.Validation("invalid_streaming", fmt.Sprintf("invalid streaming mode %q (expected client or server)", s))
		}
		if req.ApplicationProtocol == "raw" {
			return httpx.Validation("invalid_streaming", "raw listener does not support L7 streaming")
		}
		if !seen[v] {
			seen[v] = true
			cleanStreaming = append(cleanStreaming, v)
		}
	}
	req.Streaming = cleanStreaming

	if req.ApplicationProtocol == "raw" {
		req.TelemetrySampling = nil
	} else {
		if len(req.TelemetrySampling) == 0 || string(req.TelemetrySampling) == "null" {
			return httpx.Validation("missing_telemetry_sampling", "telemetry_sampling.rate must be explicitly declared (0.0 .. 1.0)")
		}
		var ts TelemetrySamplingConfig
		if err := json.Unmarshal(req.TelemetrySampling, &ts); err != nil {
			return httpx.Validation("invalid_telemetry_sampling", "telemetry_sampling must be valid JSON with numeric 'rate'")
		}
		if math.IsNaN(ts.Rate) || math.IsInf(ts.Rate, 0) || ts.Rate < 0.0 || ts.Rate > 1.0 {
			return httpx.Validation("invalid_telemetry_sampling", "telemetry_sampling.rate must be between 0.0 and 1.0")
		}
		req.TelemetrySampling, _ = json.Marshal(ts)
	}

	if len(req.ProtocolConfig) == 0 || string(req.ProtocolConfig) == "null" {
		return httpx.Validation("missing_protocol_config", "protocol_config must be explicitly declared in full")
	}
	var pc ProtocolConfig
	if err := json.Unmarshal(req.ProtocolConfig, &pc); err != nil {
		return httpx.Validation("invalid_protocol_config", fmt.Sprintf("invalid protocol_config JSON: %v", err))
	}

	var normalized ProtocolConfig
	switch req.ApplicationProtocol {
	case "http":
		if err := validateHttp1(pc.Http1); err != nil {
			return err
		}
		if err := validateHttp2(pc.Http2); err != nil {
			return err
		}
		normalized = ProtocolConfig{Http1: pc.Http1, Http2: pc.Http2}
	case "http1":
		if err := validateHttp1(pc.Http1); err != nil {
			return err
		}
		normalized = ProtocolConfig{Http1: pc.Http1}
	case "http2":
		if err := validateHttp2(pc.Http2); err != nil {
			return err
		}
		normalized = ProtocolConfig{Http2: pc.Http2}
	case "http3":
		if err := validateHttp3(pc.Http3); err != nil {
			return err
		}
		normalized = ProtocolConfig{Http3: pc.Http3}
	case "grpc":
		if err := validateGrpc(pc.Grpc); err != nil {
			return err
		}
		normalized = ProtocolConfig{Grpc: pc.Grpc}
	case "raw":
		if err := validateRaw(pc.Raw); err != nil {
			return err
		}
		normalized = ProtocolConfig{Raw: pc.Raw}
	}
	req.ProtocolConfig, _ = json.Marshal(normalized)
	return nil
}
