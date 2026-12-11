use serde::{Deserialize, Serialize};

pub const MIN_TIMEOUT_MS: u64 = 50;
pub const MAX_TIMEOUT_MS: u64 = 120_000;

pub const MAX_ALLOWED_BODY_BYTES: usize = 16_777_216;
pub const MIN_RESPONSE_BODY_BYTES: usize = 1024;
pub const MAX_ASYNC_QUEUE_CAPACITY: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationMode {
    Sync,
    Async,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayloadFormat {
    RawHttp,
    ApiGatewayV2,
    JsonEnvelope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerlessFallback {
    FailClosed,
    FailOpen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerlessInvokeConfig {
    pub etp_id: String,
    pub task_weight: u8,
    pub run_in_background: bool,
    pub function_name: Option<String>,
    pub qualifier: Option<String>,
    pub path_override: Option<String>,
    pub invocation_mode: InvocationMode,
    pub payload_format: PayloadFormat,
    pub timeout_ms: u64,
    pub max_request_body_bytes: usize,
    pub max_response_body_bytes: usize,
    pub forward_request_body: bool,
    pub forward_headers: Vec<String>,
    pub strip_headers: Vec<String>,
    pub extra_headers: Vec<(String, String)>,
    pub fallback_behavior: ServerlessFallback,
    pub async_queue_capacity: usize,
}
