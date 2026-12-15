package listener

import (
	"encoding/json"
	"time"
)

type AltSvcConfig struct {
	Port    uint16 `json:"port"`
	MaxAge  uint32 `json:"max_age"`
	Persist bool   `json:"persist"`
}

type Http1Config struct {
	MaxBodySize          uint64        `json:"max_body_size"`
	MaxHeaderSize        uint64        `json:"max_header_size"`
	IdleTimeoutMs        uint64        `json:"idle_timeout_ms"`
	MaxKeepaliveRequests uint32        `json:"max_keepalive_requests"`
	HeaderReadTimeoutMs  uint64        `json:"header_read_timeout_ms"`
	ClientBodyBufferSize uint64        `json:"client_body_buffer_size"`
	InitialBufferCap     uint64        `json:"initial_buffer_capacity"`
	ShrinkThreshold      uint64        `json:"shrink_threshold"`
	AltSvc               *AltSvcConfig `json:"alt_svc,omitempty"`
}

type Http2Config struct {
	MaxBodySize               uint64        `json:"max_body_size"`
	MaxHeaderSize             uint64        `json:"max_header_size"`
	IdleTimeoutMs             uint64        `json:"idle_timeout_ms"`
	MaxConcurrentStreams      uint32        `json:"max_concurrent_streams"`
	InitialConnWindowSize     uint32        `json:"initial_connection_window_size"`
	InitialStreamWindowSize   uint32        `json:"initial_stream_window_size"`
	MaxFrameSize              uint32        `json:"max_frame_size"`
	EnablePush                bool          `json:"enable_push"`
	MaxConsecutiveResets      uint32        `json:"max_consecutive_resets"`
	MaxPendingControlFrames   uint32        `json:"max_pending_control_frames"`
	MaxContinuationFrames     uint32        `json:"max_continuation_frames"`
	MaxSendBufferSize         uint64        `json:"max_send_buffer_size"`
	MaxRequestsPerConnection  uint32        `json:"max_requests_per_connection"`
	MaxConnectionDurationSecs uint32        `json:"max_connection_duration_secs"`
	AltSvc                    *AltSvcConfig `json:"alt_svc,omitempty"`
}

type Http3Config struct {
	MaxBodySize             uint64 `json:"max_body_size"`
	MaxHeaderSize           uint64 `json:"max_header_size"`
	IdleTimeoutMs           uint64 `json:"idle_timeout_ms"`
	MaxConcurrentStreams    uint32 `json:"max_concurrent_streams"`
	MaxConcurrentUniStreams uint32 `json:"max_concurrent_uni_streams"`
	MaxQpackTableCapacity   uint64 `json:"max_qpack_table_capacity"`
}

type GrpcConfig struct {
	MaxMessageSize          uint64 `json:"max_message_size"`
	MaxHeaderSize           uint64 `json:"max_header_size"`
	IdleTimeoutMs           uint64 `json:"idle_timeout_ms"`
	MaxConcurrentStreams    uint32 `json:"max_concurrent_streams"`
	KeepalivePingIntervalMs uint64 `json:"keepalive_ping_interval_ms"`
	KeepalivePingTimeoutMs  uint64 `json:"keepalive_ping_timeout_ms"`
	MaxCallDurationMs       uint64 `json:"max_call_duration_ms"`
}

type RawConfig struct {
	CopyBufferSize uint64 `json:"copy_buffer_size"`
	IdleTimeoutMs  uint64 `json:"idle_timeout_ms"`
}

type AiModelMapping struct {
	Model         string `json:"model"`
	LlmUpstreamID string `json:"llm_upstream_id"`
}

type AiGuardrailConfig struct {
	Enabled               bool     `json:"enabled"`
	Action                string   `json:"action,omitempty"`
	ScanOutput            bool     `json:"scan_output"`
	DetectSecrets         bool     `json:"detect_secrets"`
	DetectPII             bool     `json:"detect_pii"`
	DetectPromptInjection bool     `json:"detect_prompt_injection"`
	BlockedTerms          []string `json:"blocked_terms,omitempty"`
}

type AiCacheConfig struct {
	Enabled             bool    `json:"enabled"`
	L1MaxBytes          uint64  `json:"l1_max_bytes,omitempty"`
	TTLSecs             uint64  `json:"ttl_secs,omitempty"`
	SemanticEnabled     bool    `json:"semantic_enabled"`
	EmbeddingUpstreamID string  `json:"embedding_upstream_id,omitempty"`
	EmbeddingModel      string  `json:"embedding_model,omitempty"`
	VectorETPID         string  `json:"vector_etp_id,omitempty"`
	SimilarityThreshold float64 `json:"similarity_threshold,omitempty"`
	MaxL2Candidates     uint32  `json:"max_l2_candidates,omitempty"`
	ChargeQuotaOnHit    bool    `json:"charge_quota_on_hit"`
}

type AiConfig struct {
	QuotaETPID    string             `json:"quota_etp_id"`
	ModelMappings []AiModelMapping   `json:"model_mappings"`
	MaxBodyBytes  uint64             `json:"max_body_bytes,omitempty"`
	IdleTimeoutMs uint64             `json:"idle_timeout_ms,omitempty"`
	Guardrail     *AiGuardrailConfig `json:"guardrail,omitempty"`
	Cache         *AiCacheConfig     `json:"cache,omitempty"`
}

type ProtocolConfig struct {
	Http1 *Http1Config `json:"http1,omitempty"`
	Http2 *Http2Config `json:"http2,omitempty"`
	Http3 *Http3Config `json:"http3,omitempty"`
	Grpc  *GrpcConfig  `json:"grpc,omitempty"`
	Raw   *RawConfig   `json:"raw,omitempty"`
	Ai    *AiConfig    `json:"ai,omitempty"`
}

type TelemetrySamplingConfig struct {
	Rate float64 `json:"rate"`
}

type XdpConfig struct {
	Interface  string   `json:"interface"`
	Engine     string   `json:"engine"`
	AttachMode string   `json:"attach_mode"`
	ZeroCopy   bool     `json:"zero_copy,omitempty"`
	FrameCount uint32   `json:"frame_count,omitempty"`
	DropIPv4   []string `json:"drop_ipv4,omitempty"`
}

type Listener struct {
	ID                string          `json:"id"`
	Address           string          `json:"address"`
	Protocol          string          `json:"protocol"`
	Streaming         []string        `json:"streaming"`
	TLSEnabled        bool            `json:"tls_enabled"`
	TelemetrySampling json.RawMessage `json:"telemetry_sampling,omitempty"`
	XDP               json.RawMessage `json:"xdp,omitempty"`
	ProtocolConfig    json.RawMessage `json:"protocol_config"`
	Enabled           bool            `json:"enabled"`
	Version           int64           `json:"version"`
	CreatedAt         time.Time       `json:"created_at"`
	UpdatedAt         time.Time       `json:"updated_at"`
}

type UpsertRequest struct {
	ID                string          `json:"id,omitempty"`
	Address           string          `json:"address"`
	Protocol          string          `json:"protocol"`
	Streaming         []string        `json:"streaming"`
	TLSEnabled        bool            `json:"tls_enabled"`
	TelemetrySampling json.RawMessage `json:"telemetry_sampling,omitempty"`
	XDP               json.RawMessage `json:"xdp,omitempty"`
	ProtocolConfig    json.RawMessage `json:"protocol_config"`
	Enabled           *bool           `json:"enabled,omitempty"`
}

func IsUDP(protocol string) bool {
	return protocol == "http3" || protocol == "grpc_h3" || protocol == "udp" || protocol == "ai_h3"
}

func IsQUIC(protocol string) bool {
	return protocol == "http3" || protocol == "grpc_h3" || protocol == "ai_h3"
}

func SocketTransport(protocol string) string {
	if IsUDP(protocol) {
		return "udp"
	}
	return "tcp"
}
