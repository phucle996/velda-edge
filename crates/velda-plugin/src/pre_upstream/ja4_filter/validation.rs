use serde_json::Value;

use crate::error::PluginError;
use crate::pre_upstream::ja4_filter::config::{Ja4FilterConfig, parse_ja4_entry};

pub(crate) fn validate_ja4_filter_config(
    plugin_id: &str,
    raw_config: &Value,
) -> Result<Value, PluginError> {
    let mut cfg: Ja4FilterConfig = serde_json::from_value(raw_config.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Invalid configuration for plugin '{plugin_id}' (ja4_filter): {e}"
        ))
    })?;

    if cfg.deny.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' (ja4_filter) requires at least one entry in 'deny'"
        )));
    }

    for entry in &mut cfg.deny {
        let trimmed = entry.trim().to_string();
        parse_ja4_entry(&trimmed)
            .map_err(|e| PluginError::Config(format!("Plugin '{plugin_id}' (ja4_filter): {e}")))?;
        *entry = trimmed;
    }

    cfg.deny.sort_unstable();
    cfg.deny.dedup();

    serde_json::to_value(&cfg).map_err(|e| {
        PluginError::Config(format!(
            "Failed to serialize normalized config for '{plugin_id}': {e}"
        ))
    })
}
