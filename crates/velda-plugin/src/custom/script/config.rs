use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use velda_container::ContainerLimits;
pub use velda_container::{
    ContainerFailMode as CustomFailMode, DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES,
    DEFAULT_FUEL_LIMIT, DEFAULT_LOG_BYTES, DEFAULT_MEMORY_BYTES, MAX_CALL_DEPTH, MAX_CODE_BYTES,
    MAX_FUEL_LIMIT, MAX_LOG_BYTES, MAX_MEMORY_BYTES, MIN_CALL_DEPTH, MIN_CODE_BYTES,
    MIN_FUEL_LIMIT, MIN_MEMORY_BYTES,
};

use crate::error::PluginError;

pub const MAX_ENV_COUNT: usize = 64;
pub const MAX_ENV_KEY_BYTES: usize = 128;
pub const MAX_ENV_VAL_BYTES: usize = 8192;
pub const DEFAULT_SLICE_FUEL: u64 = 50_000;
pub const DEFAULT_MAX_CONCURRENCY_PER_CORE: u16 = 8;
pub const MAX_CONCURRENCY_PER_CORE: u16 = 64;
pub const DEFAULT_IDLE_TTL_MS: u64 = 60_000;

#[inline]
const fn default_call_depth() -> u16 {
    DEFAULT_CALL_DEPTH
}

#[inline]
const fn default_fuel_limit() -> u64 {
    DEFAULT_FUEL_LIMIT
}

#[inline]
const fn default_code_bytes() -> u32 {
    DEFAULT_CODE_BYTES
}

#[inline]
const fn default_slice_fuel() -> u64 {
    DEFAULT_SLICE_FUEL
}

#[inline]
const fn default_max_concurrency() -> u16 {
    DEFAULT_MAX_CONCURRENCY_PER_CORE
}

#[inline]
const fn default_idle_ttl_ms() -> u64 {
    DEFAULT_IDLE_TTL_MS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomScriptConfig {
    pub artifact_sha256: String,
    pub task_weight: u8,
    pub run_in_background: bool,
    pub fail_mode: CustomFailMode,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub max_memory_bytes: u32,
    pub max_log_bytes: u32,
    #[serde(default = "default_call_depth")]
    pub max_call_depth: u16,
    #[serde(default = "default_fuel_limit")]
    pub max_fuel: u64,
    #[serde(default = "default_slice_fuel")]
    pub slice_fuel: u64,
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency_per_core: u16,
    #[serde(default = "default_idle_ttl_ms")]
    pub idle_ttl_ms: u64,
    #[serde(default = "default_code_bytes")]
    pub max_code_bytes: u32,
}

impl CustomScriptConfig {
    #[inline]
    pub const fn container_limits(&self) -> ContainerLimits {
        ContainerLimits {
            max_memory_bytes: self.max_memory_bytes,
            max_log_bytes: self.max_log_bytes,
            max_call_depth: self.max_call_depth,
            max_fuel: self.max_fuel,
            max_code_bytes: self.max_code_bytes,
        }
    }
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn validate_custom_script_config(
    plugin_id: &str,
    raw: &serde_json::Value,
) -> Result<CustomScriptConfig, PluginError> {
    let cfg: CustomScriptConfig = serde_json::from_value(raw.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete custom_script config: {e}"
        ))
    })?;

    if cfg.task_weight > crate::task::MAX_TASK_WEIGHT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' task_weight {} out of bounds (0..={})",
            cfg.task_weight,
            crate::task::MAX_TASK_WEIGHT
        )));
    }
    if !is_valid_sha256_hex(&cfg.artifact_sha256) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' artifact_sha256 must be 64 lowercase hex characters"
        )));
    }
    cfg.container_limits()
        .validate()
        .map_err(|e| PluginError::Config(format!("Plugin '{plugin_id}' {e}")))?;

    if cfg.env.len() > MAX_ENV_COUNT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' exceeds max env count ({MAX_ENV_COUNT})"
        )));
    }
    for (k, v) in &cfg.env {
        if k.is_empty() || k.len() > MAX_ENV_KEY_BYTES || v.len() > MAX_ENV_VAL_BYTES {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}' env '{k}' exceeds size limits"
            )));
        }
    }
    if cfg.slice_fuel < MIN_FUEL_LIMIT || cfg.slice_fuel > MAX_FUEL_LIMIT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' slice_fuel {} out of bounds",
            cfg.slice_fuel
        )));
    }
    if cfg.max_concurrency_per_core == 0 || cfg.max_concurrency_per_core > MAX_CONCURRENCY_PER_CORE
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' max_concurrency_per_core {} out of bounds (1..={MAX_CONCURRENCY_PER_CORE})",
            cfg.max_concurrency_per_core
        )));
    }

    Ok(cfg)
}
