use serde::{Deserialize, Serialize};

pub use super::super::DomainHeader;

pub const CURRENT_COMPILER_VERSION: u32 = 7;
pub(super) const TAG_LISTENERS: [u8; 8] = *b"LISTENER";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenersFile {
    pub schema_version: u32,
    pub listeners: Vec<ListenerConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenerApplicationConfig {
    pub protocol: String,
    pub streaming: velda_core::StreamingMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Http1ListenerConfig {
    #[serde(default)]
    pub max_body_size: Option<usize>,
    #[serde(default)]
    pub max_header_size: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_keepalive_requests: Option<u32>,
    #[serde(default)]
    pub header_read_timeout_ms: Option<u64>,
    #[serde(default)]
    pub client_body_buffer_size: Option<usize>,
    #[serde(default)]
    pub initial_buffer_capacity: Option<usize>,
    #[serde(default)]
    pub shrink_threshold: Option<usize>,
    #[serde(default)]
    pub alt_svc: Option<AltSvcConfig>,
}

const fn default_alt_svc_max_age() -> u32 {
    86400
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AltSvcConfig {
    pub port: u16,
    #[serde(default = "default_alt_svc_max_age")]
    pub max_age: u32,
    #[serde(default)]
    pub persist: bool,
}

impl AltSvcConfig {
    pub fn to_header_value_string(&self) -> String {
        if self.persist {
            format!("h3=\":{}\"; ma={}; persist=1", self.port, self.max_age)
        } else {
            format!("h3=\":{}\"; ma={}", self.port, self.max_age)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Http2ListenerConfig {
    #[serde(default)]
    pub max_body_size: Option<usize>,
    #[serde(default)]
    pub max_header_size: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_concurrent_streams: Option<u32>,
    #[serde(default)]
    pub initial_connection_window_size: Option<u32>,
    #[serde(default)]
    pub initial_stream_window_size: Option<u32>,
    #[serde(default)]
    pub max_frame_size: Option<u32>,
    #[serde(default)]
    pub enable_push: Option<bool>,
    #[serde(default)]
    pub max_consecutive_resets: Option<u32>,
    #[serde(default)]
    pub max_pending_control_frames: Option<u32>,
    #[serde(default)]
    pub max_continuation_frames: Option<u32>,
    #[serde(default)]
    pub max_send_buffer_size: Option<usize>,
    #[serde(default)]
    pub max_requests_per_connection: Option<u32>,
    #[serde(default)]
    pub max_connection_duration_secs: Option<u32>,
    #[serde(default)]
    pub alt_svc: Option<AltSvcConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GrpcListenerConfig {
    #[serde(default)]
    pub max_message_size: Option<usize>,
    #[serde(default)]
    pub max_header_size: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_concurrent_streams: Option<u32>,
    #[serde(default)]
    pub keepalive_ping_interval_ms: Option<u64>,
    #[serde(default)]
    pub keepalive_ping_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_call_duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Http3ListenerConfig {
    #[serde(default)]
    pub max_body_size: Option<usize>,
    #[serde(default)]
    pub max_header_size: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_concurrent_streams: Option<u32>,
    #[serde(default)]
    pub max_concurrent_uni_streams: Option<u32>,
    #[serde(default)]
    pub max_qpack_table_capacity: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TcpListenerConfig {
    #[serde(default)]
    pub copy_buffer_size: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiModelMappingConfig {
    pub model: String,
    pub llm_upstream_id: String,
}

fn default_guardrail_action() -> String {
    "block".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AiGuardrailConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_guardrail_action")]
    pub action: String,
    #[serde(default)]
    pub scan_output: bool,
    #[serde(default)]
    pub detect_secrets: bool,
    #[serde(default)]
    pub detect_pii: bool,
    #[serde(default)]
    pub detect_prompt_injection: bool,
    #[serde(default)]
    pub blocked_terms: Vec<String>,
}

fn default_cache_l1_bytes() -> usize {
    velda_ai::cache::CACHE_DEFAULT_L1_BYTES
}

const fn default_cache_ttl_secs() -> u64 {
    velda_ai::cache::CACHE_DEFAULT_TTL_SECS
}

const fn default_cache_threshold() -> f32 {
    velda_ai::cache::CACHE_DEFAULT_THRESHOLD
}

const fn default_cache_max_l2_candidates() -> usize {
    velda_ai::cache::CACHE_DEFAULT_MAX_L2_CANDIDATES
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiCacheConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_cache_l1_bytes")]
    pub l1_max_bytes: usize,
    #[serde(default = "default_cache_ttl_secs")]
    pub ttl_secs: u64,
    #[serde(default)]
    pub semantic_enabled: bool,
    #[serde(default)]
    pub embedding_upstream_id: Option<String>,
    #[serde(default)]
    pub embedding_model: Option<String>,
    #[serde(default)]
    pub vector_etp_id: Option<String>,
    #[serde(default = "default_cache_threshold")]
    pub similarity_threshold: f32,
    #[serde(default = "default_cache_max_l2_candidates")]
    pub max_l2_candidates: usize,
    #[serde(default)]
    pub charge_quota_on_hit: bool,
}

impl Default for AiCacheConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            l1_max_bytes: default_cache_l1_bytes(),
            ttl_secs: default_cache_ttl_secs(),
            semantic_enabled: false,
            embedding_upstream_id: None,
            embedding_model: None,
            vector_etp_id: None,
            similarity_threshold: default_cache_threshold(),
            max_l2_candidates: default_cache_max_l2_candidates(),
            charge_quota_on_hit: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AiListenerConfig {
    pub quota_etp_id: String,
    #[serde(default)]
    pub model_mappings: Vec<AiModelMappingConfig>,
    #[serde(default)]
    pub max_body_bytes: Option<usize>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub guardrail: Option<AiGuardrailConfig>,
    #[serde(default)]
    pub cache: Option<AiCacheConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListenerTelemetrySamplingConfig {
    pub rate: f64,
}

fn default_xdp_engine() -> String {
    "pass_filter".to_string()
}

fn default_xdp_attach_mode() -> String {
    "skb".to_string()
}

fn default_xdp_zero_copy_mode() -> String {
    "copy".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListenerXdpConfig {
    pub interface: String,
    #[serde(default = "default_xdp_engine")]
    pub engine: String,
    #[serde(default = "default_xdp_attach_mode")]
    pub attach_mode: String,
    #[serde(default = "default_xdp_zero_copy_mode")]
    pub zero_copy_mode: String,
    #[serde(default)]
    pub frame_count: Option<u32>,
    #[serde(default)]
    pub drop_ipv4: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenerConfig {
    pub id: String,
    pub address: String,
    pub application: ListenerApplicationConfig,
    pub tls: ListenerTlsConfig,
    #[serde(default)]
    pub http1: Option<Http1ListenerConfig>,
    #[serde(default)]
    pub http2: Option<Http2ListenerConfig>,
    #[serde(default)]
    pub grpc: Option<GrpcListenerConfig>,
    #[serde(default)]
    pub http3: Option<Http3ListenerConfig>,
    #[serde(default)]
    pub tcp: Option<TcpListenerConfig>,
    #[serde(default)]
    pub ai: Option<AiListenerConfig>,
    #[serde(default)]
    pub telemetry_sampling: Option<ListenerTelemetrySamplingConfig>,
    #[serde(default)]
    pub xdp: Option<ListenerXdpConfig>,
}

impl ListenerConfig {
    #[inline]
    pub const fn listener_id(&self) -> u32 {
        velda_core::fnv1a_hash_32(self.id.as_str())
    }

    #[inline]
    pub fn is_udp(&self) -> bool {
        let p = self.application.protocol.as_str();
        p.eq_ignore_ascii_case("http3")
            || p.eq_ignore_ascii_case("grpc_h3")
            || p.eq_ignore_ascii_case("udp")
    }

    #[inline]
    pub fn is_quic(&self) -> bool {
        let p = self.application.protocol.as_str();
        p.eq_ignore_ascii_case("http3") || p.eq_ignore_ascii_case("grpc_h3")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ListenerTlsConfig {
    pub enabled: bool,
}
