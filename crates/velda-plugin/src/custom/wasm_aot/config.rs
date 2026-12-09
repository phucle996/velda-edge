use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::PluginError;

pub const DEFAULT_FUEL_LIMIT: u64 = 100_000;
pub const MIN_FUEL_LIMIT: u64 = 1_000;
pub const MAX_FUEL_LIMIT: u64 = 50_000_000;
pub const MAX_PARAMS_COUNT: usize = 64;
pub const MAX_PARAM_KEY_BYTES: usize = 128;
pub const MAX_PARAM_VAL_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomFailMode {
    FailClosed,
    FailOpen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomWasmConfig {
    pub artifact_sha256: String,
    pub task_weight: u8,
    pub run_in_background: bool,
    pub fuel_limit: u64,
    pub fail_mode: CustomFailMode,
    pub params: BTreeMap<String, String>,
    pub warm_slots_per_core: u8,
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn validate_custom_wasm_config(
    plugin_id: &str,
    raw: &serde_json::Value,
) -> Result<CustomWasmConfig, PluginError> {
    let cfg: CustomWasmConfig = serde_json::from_value(raw.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete custom_wasm config: {e}"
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
    if cfg.fuel_limit < MIN_FUEL_LIMIT || cfg.fuel_limit > MAX_FUEL_LIMIT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' fuel_limit {} out of bounds ({MIN_FUEL_LIMIT}..={MAX_FUEL_LIMIT})",
            cfg.fuel_limit
        )));
    }
    if !(1..=8).contains(&cfg.warm_slots_per_core) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' warm_slots_per_core {} out of bounds (1..=8)",
            cfg.warm_slots_per_core
        )));
    }
    if cfg.params.len() > MAX_PARAMS_COUNT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' exceeds max params count ({MAX_PARAMS_COUNT})"
        )));
    }
    for (k, v) in &cfg.params {
        if k.is_empty() || k.len() > MAX_PARAM_KEY_BYTES || v.len() > MAX_PARAM_VAL_BYTES {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}' param '{k}' exceeds size limits"
            )));
        }
    }

    Ok(cfg)
}
