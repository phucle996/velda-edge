use super::config::MethodFilterConfig;
use crate::error::PluginError;

fn is_valid_method_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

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
        let upper = method.trim().to_ascii_uppercase();
        if !is_valid_method_token(&upper) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid HTTP method token '{method}'"
            )));
        }
        normalized.push(upper);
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
