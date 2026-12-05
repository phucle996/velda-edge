use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub const MAX_API_KEY_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyMode {
    #[default]
    Local,
    External,
}

#[inline(always)]
const fn default_cache_ttl_secs() -> u64 {
    300
}

#[inline(always)]
const fn default_negative_ttl_secs() -> u64 {
    30
}

#[inline(always)]
const fn default_cache_slots_per_core() -> usize {
    256
}

#[inline(always)]
fn default_key_prefix() -> String {
    "velda:api_keys".to_string()
}

#[inline(always)]
fn default_table_name() -> String {
    "velda_api_keys".to_string()
}

#[inline(always)]
const fn default_request_timeout_ms() -> u64 {
    2000
}

#[inline(always)]
fn default_fallback_behavior() -> String {
    "reject".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiKeyEntryConfig {
    pub key: String,

    #[serde(default)]
    pub expires_at: u64,

    #[serde(default)]
    pub inject_headers: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiKeyAuthConfig {
    #[serde(default)]
    pub mode: ApiKeyMode,

    pub header_name: String,

    #[serde(default)]
    pub strip_prefix: Option<String>,

    #[serde(default)]
    pub query_param: Option<String>,

    #[serde(default)]
    pub hide_credentials: bool,

    #[serde(default = "default_cache_ttl_secs")]
    pub cache_ttl_secs: u64,

    #[serde(default = "default_negative_ttl_secs")]
    pub negative_ttl_secs: u64,

    #[serde(default = "default_cache_slots_per_core")]
    pub cache_slots_per_core: usize,

    #[serde(default)]
    pub keys: Vec<ApiKeyEntryConfig>,

    #[serde(default)]
    pub etp_id: Option<String>,

    #[serde(default = "default_key_prefix")]
    pub key_prefix: String,

    #[serde(default = "default_table_name")]
    pub table_name: String,

    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,

    #[serde(default = "default_fallback_behavior")]
    pub fallback_behavior: String,
}
