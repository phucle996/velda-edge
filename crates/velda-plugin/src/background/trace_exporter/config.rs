use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceExporterConfig {
    pub targets: Vec<TraceTargetConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceTargetConfig {
    pub etp_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etp_kind: Option<String>,
    #[serde(default = "default_service_name")]
    pub service_name: String,
    #[serde(default = "default_flush_interval")]
    pub flush_interval_ms: u64,
    #[serde(default = "default_max_batch_size")]
    pub max_batch_size: usize,
    #[serde(default = "default_request_timeout")]
    pub request_timeout_ms: u64,
}

fn default_service_name() -> String {
    "velda-edge".to_string()
}

fn default_flush_interval() -> u64 {
    1000
}

fn default_max_batch_size() -> usize {
    1000
}

fn default_request_timeout() -> u64 {
    5000
}

impl Default for TraceTargetConfig {
    fn default() -> Self {
        Self {
            etp_id: String::new(),
            etp_kind: None,
            service_name: default_service_name(),
            flush_interval_ms: default_flush_interval(),
            max_batch_size: default_max_batch_size(),
            request_timeout_ms: default_request_timeout(),
        }
    }
}
