use velda_core::HttpMethod;

use super::config::MethodFilterConfig;
use crate::error::PluginError;

pub fn validate_method_filter_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<MethodFilterConfig, PluginError> {
    let mut cfg: MethodFilterConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete method_filter config: {e}"
        ))
    })?;

    if cfg.allowed_methods.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': allowed_methods cannot be empty"
        )));
    }

    let mut normalized = Vec::with_capacity(cfg.allowed_methods.len());
    for method in &cfg.allowed_methods {
        let parsed = HttpMethod::from_str_ascii_case(method.trim());
        if parsed == HttpMethod::Unknown {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': unsupported HTTP method '{method}'"
            )));
        }
        normalized.push(parsed.as_str().to_owned());
    }

    normalized.sort_unstable();
    normalized.dedup();
    cfg.allowed_methods = normalized;

    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_config() {
        let cfg = validate_method_filter_config(
            "method_filter",
            &json!({ "allowed_methods": ["get", " POST ", "GET", "options"] }),
        )
        .unwrap();
        assert_eq!(cfg.allowed_methods, vec!["GET", "OPTIONS", "POST"]);

        assert!(
            validate_method_filter_config("method_filter", &json!({ "allowed_methods": [] }))
                .is_err()
        );
        assert!(
            validate_method_filter_config(
                "method_filter",
                &json!({ "allowed_methods": ["GET", "BAD METHOD"] })
            )
            .is_err()
        );
    }
}
