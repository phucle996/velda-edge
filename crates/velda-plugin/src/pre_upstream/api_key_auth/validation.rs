use std::collections::HashSet;

use serde_json::Value;

use crate::error::PluginError;
use crate::pre_upstream::api_key_auth::config::{ApiKeyAuthConfig, ApiKeyMode, MAX_API_KEY_LEN};

fn is_valid_header_name(h: &str) -> bool {
    let trimmed = h.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.bytes().all(|b| {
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

fn is_valid_sql_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
}

pub(crate) fn validate_api_key_auth_config(
    plugin_id: &str,
    raw_config: &Value,
) -> Result<ApiKeyAuthConfig, PluginError> {
    let mut cfg: ApiKeyAuthConfig = serde_json::from_value(raw_config.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has invalid api_key_auth config: {e}"
        ))
    })?;

    cfg.header_name = cfg.header_name.trim().to_ascii_lowercase();
    if !is_valid_header_name(&cfg.header_name) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': invalid header_name '{}'",
            cfg.header_name
        )));
    }

    if let Some(prefix) = cfg.strip_prefix.as_mut()
        && (prefix.trim().is_empty() || prefix.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0))
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': strip_prefix must be non-empty without control bytes"
        )));
    }

    if let Some(qp) = cfg.query_param.as_mut() {
        let trimmed = qp.trim();
        if trimmed.is_empty()
            || trimmed
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b == b'=')
        {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid query_param '{}'",
                qp
            )));
        }
        *qp = trimmed.to_string();
    }

    if cfg.cache_ttl_secs == 0 || cfg.cache_ttl_secs > 86_400 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': cache_ttl_secs ({}) must be in 1..=86400",
            cfg.cache_ttl_secs
        )));
    }

    if cfg.negative_ttl_secs > 3600 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': negative_ttl_secs ({}) must be in 0..=3600",
            cfg.negative_ttl_secs
        )));
    }

    if cfg.cache_slots_per_core < 256 || cfg.cache_slots_per_core > 65_536 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': cache_slots_per_core ({}) must be in 256..=65536",
            cfg.cache_slots_per_core
        )));
    }
    cfg.cache_slots_per_core = cfg.cache_slots_per_core.next_power_of_two();

    match cfg.mode {
        ApiKeyMode::Local => {
            if cfg.etp_id.is_some() {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': etp_id is forbidden when mode is 'local'"
                )));
            }
            if cfg.keys.is_empty() {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': keys list cannot be empty in 'local' mode"
                )));
            }
            let mut seen_keys = HashSet::with_capacity(cfg.keys.len());
            for (idx, entry) in cfg.keys.iter_mut().enumerate() {
                let trimmed = entry.key.trim().to_string();
                if trimmed.is_empty() || trimmed.len() > MAX_API_KEY_LEN {
                    return Err(PluginError::Config(format!(
                        "Plugin '{plugin_id}': key at index {idx} length {} must be within 1..={MAX_API_KEY_LEN} bytes",
                        trimmed.len()
                    )));
                }
                if !seen_keys.insert(trimmed.clone()) {
                    return Err(PluginError::Config(format!(
                        "Plugin '{plugin_id}': duplicate key at index {idx}"
                    )));
                }
                entry.key = trimmed;

                for (hname, hval) in &entry.inject_headers {
                    if !is_valid_header_name(hname) {
                        return Err(PluginError::Config(format!(
                            "Plugin '{plugin_id}': key at index {idx} has invalid inject_headers name '{hname}'"
                        )));
                    }
                    if hval.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                        return Err(PluginError::Config(format!(
                            "Plugin '{plugin_id}': inject_headers value for '{hname}' contains control bytes"
                        )));
                    }
                }
            }
        }
        ApiKeyMode::External => {
            let etp_id = cfg
                .etp_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    PluginError::Config(format!(
                        "Plugin '{plugin_id}': mode 'external' requires non-empty 'etp_id'"
                    ))
                })?
                .to_string();
            cfg.etp_id = Some(etp_id);

            if !cfg.keys.is_empty() {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': static 'keys' must be empty when mode is 'external'"
                )));
            }

            cfg.key_prefix = cfg.key_prefix.trim().to_string();
            if cfg.key_prefix.is_empty()
                || cfg
                    .key_prefix
                    .bytes()
                    .any(|b| b == b'\r' || b == b'\n' || b == 0)
            {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': key_prefix must be non-empty without control bytes"
                )));
            }

            cfg.table_name = cfg.table_name.trim().to_string();
            if !is_valid_sql_identifier(&cfg.table_name) {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid table_name '{}'",
                    cfg.table_name
                )));
            }

            if !(100..=30_000).contains(&cfg.request_timeout_ms) {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': request_timeout_ms ({}) must be in 100..=30000",
                    cfg.request_timeout_ms
                )));
            }

            cfg.fallback_behavior = cfg.fallback_behavior.trim().to_ascii_lowercase();
            if cfg.fallback_behavior != "reject" && cfg.fallback_behavior != "allow" {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': fallback_behavior must be 'reject' or 'allow', got '{}'",
                    cfg.fallback_behavior
                )));
            }
        }
    }

    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_config() {
        let local = json!({
            "header_name": "  X-API-Key ",
            "hide_credentials": true,
            "cache_ttl_secs": 120,
            "negative_ttl_secs": 15,
            "cache_slots_per_core": 300,
            "keys": [{ "key": "sk-test-1234567890", "inject_headers": { "x-user-id": "u1" } }]
        });
        let cfg = validate_api_key_auth_config("api_key_auth", &local).unwrap();
        assert_eq!(cfg.mode, ApiKeyMode::Local);
        assert_eq!(cfg.header_name, "x-api-key");
        assert_eq!(cfg.cache_slots_per_core, 512);

        let ext = json!({
            "mode": "external",
            "header_name": "Authorization",
            "strip_prefix": "Bearer ",
            "query_param": "api_key",
            "etp_id": "redis-keys",
            "table_name": "velda.api_keys"
        });
        let cfg = validate_api_key_auth_config("api_key_auth", &ext).unwrap();
        assert_eq!(cfg.mode, ApiKeyMode::External);
        assert_eq!(cfg.header_name, "authorization");
        assert_eq!(cfg.etp_id.as_deref(), Some("redis-keys"));
    }

    #[test]
    fn reject_invalid_config() {
        let too_long = "a".repeat(MAX_API_KEY_LEN + 1);
        for raw in [
            json!({ "header_name": "x-api-key", "keys": [{ "key": too_long }] }),
            json!({ "header_name": "x-api-key", "keys": [] }),
            json!({ "header_name": "x-api-key", "keys": [{ "key": "abc" }, { "key": "abc" }] }),
            json!({ "mode": "external", "header_name": "x-api-key" }),
            json!({ "mode": "local", "header_name": "x-api-key", "etp_id": "redis-1", "keys": [{ "key": "abc" }] }),
        ] {
            assert!(validate_api_key_auth_config("api_key_auth", &raw).is_err());
        }
    }
}
