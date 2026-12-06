use http::HeaderName;
use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CanaryHeaderRuleConfig {
    pub(super) name: String,
    pub(super) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CanarySchemaConfig {
    pub(super) canary_upstream: String,
    pub(super) ratio: u32,
    #[serde(default)]
    pub(super) rules: Vec<CanaryHeaderRuleConfig>,
    pub(super) hash_headers: Vec<String>,
}

pub(crate) fn validate_canary_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<CanarySchemaConfig, PluginError> {
    let cfg: CanarySchemaConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete canary config: {e}"
        ))
    })?;

    if cfg.canary_upstream.trim().is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': canary_upstream cannot be empty"
        )));
    }

    if cfg.ratio == 0 || cfg.ratio >= 1000 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': ratio ({}) must be between 1 and 999 (disable canary for 0, route directly to target upstream for 1000)",
            cfg.ratio
        )));
    }

    for (idx, rule) in cfg.rules.iter().enumerate() {
        if HeaderName::from_bytes(rule.name.trim().as_bytes()).is_err() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': rule at index {idx} has invalid header name '{}'",
                rule.name
            )));
        }

        if rule.value.trim().is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': rule at index {idx} requires non-empty value",
            )));
        }
    }

    if cfg.hash_headers.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': hash_headers cannot be empty (at least one RFC 9110 header is required)"
        )));
    }

    for (idx, hdr) in cfg.hash_headers.iter().enumerate() {
        if HeaderName::from_bytes(hdr.trim().as_bytes()).is_err() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': hash_headers[{idx}] has invalid header name '{hdr}'"
            )));
        }
    }

    Ok(cfg)
}
