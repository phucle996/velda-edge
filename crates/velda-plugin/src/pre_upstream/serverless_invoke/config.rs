use serde::{Deserialize, Serialize};

pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;
pub const MIN_TIMEOUT_MS: u64 = 50;
pub const MAX_TIMEOUT_MS: u64 = 120_000;

pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 1_048_576;
pub const MAX_ALLOWED_BODY_BYTES: usize = 16_777_216;
pub const DEFAULT_MAX_RESPONSE_BODY_BYTES: usize = 4_194_304;
pub const MIN_RESPONSE_BODY_BYTES: usize = 1024;

pub const DEFAULT_ASYNC_QUEUE_CAPACITY: usize = 1024;
pub const MAX_ASYNC_QUEUE_CAPACITY: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationMode {
    #[default]
    Sync,
    Async,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayloadFormat {
    #[default]
    RawHttp,
    ApiGatewayV2,
    JsonEnvelope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerlessFallback {
    #[default]
    FailClosed,
    FailOpen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerlessInvokeConfig {
    pub etp_id: String,
    #[serde(default)]
    pub function_name: Option<String>,
    #[serde(default)]
    pub qualifier: Option<String>,
    #[serde(default)]
    pub path_override: Option<String>,
    #[serde(default)]
    pub invocation_mode: InvocationMode,
    #[serde(default)]
    pub payload_format: PayloadFormat,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_request_body_bytes")]
    pub max_request_body_bytes: usize,
    #[serde(default = "default_max_response_body_bytes")]
    pub max_response_body_bytes: usize,
    #[serde(default = "default_forward_request_body")]
    pub forward_request_body: bool,
    #[serde(default)]
    pub forward_headers: Vec<String>,
    #[serde(default)]
    pub strip_headers: Vec<String>,
    #[serde(default)]
    pub extra_headers: Vec<(String, String)>,
    #[serde(default)]
    pub fallback_behavior: ServerlessFallback,
    #[serde(default = "default_async_queue_capacity")]
    pub async_queue_capacity: usize,
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

fn default_max_request_body_bytes() -> usize {
    DEFAULT_MAX_REQUEST_BODY_BYTES
}

fn default_max_response_body_bytes() -> usize {
    DEFAULT_MAX_RESPONSE_BODY_BYTES
}

fn default_forward_request_body() -> bool {
    true
}

fn default_async_queue_capacity() -> usize {
    DEFAULT_ASYNC_QUEUE_CAPACITY
}
