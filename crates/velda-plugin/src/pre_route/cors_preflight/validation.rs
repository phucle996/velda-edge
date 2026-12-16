use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorsPreflightConfig {
    pub allowed_origins: Vec<String>,
    pub allowed_methods: Vec<String>,
    pub allowed_headers: Vec<String>,
    pub allow_credentials: bool,
    pub max_age_secs: u64,
}

fn validate_origin_pattern(
    pattern: &str,
    allow_credentials: bool,
    plugin_id: &str,
) -> Result<(), PluginError> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': origin pattern cannot be empty"
        )));
    }

    if trimmed == "*" {
        if allow_credentials {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': allow_credentials cannot be true when allowed_origins contains '*' (RFC 6454 / Fetch Spec violation)"
            )));
        }
        return Ok(());
    }

    if trimmed.eq_ignore_ascii_case("null") {
        if allow_credentials {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': allow_credentials cannot be true when allowed_origins contains 'null' (security risk: credential exposure to sandboxed contexts)"
            )));
        }
        return Ok(());
    }

    let after_scheme = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        rest
    } else {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': origin '{trimmed}' must start with 'http://' or 'https://'"
        )));
    };

    if after_scheme.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': origin '{trimmed}' has empty authority"
        )));
    }

    if after_scheme.contains('/')
        || after_scheme.contains('@')
        || after_scheme.contains('?')
        || after_scheme.contains('#')
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': origin '{trimmed}' must not contain path, userinfo, query, or fragment"
        )));
    }

    if after_scheme.contains('*') {
        if !after_scheme.starts_with("*.") {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': wildcard origin '{trimmed}' must use '*.domain' syntax immediately after scheme (e.g. 'https://*.example.com')"
            )));
        }
        let host_rest = &after_scheme[2..];
        if host_rest.is_empty() || host_rest.contains('*') || host_rest.starts_with('.') {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid wildcard origin pattern '{trimmed}'"
            )));
        }
    }

    Ok(())
}

fn is_valid_http_method(m: &str) -> bool {
    let trimmed = m.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn is_valid_header_name(h: &str) -> bool {
    let trimmed = h.trim();
    if trimmed == "*" {
        return true;
    }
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

pub fn validate_cors_preflight_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<CorsPreflightConfig, PluginError> {
    let cfg: CorsPreflightConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete cors_preflight config: {e}"
        ))
    })?;

    if cfg.allowed_origins.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': allowed_origins cannot be empty"
        )));
    }

    for origin in &cfg.allowed_origins {
        validate_origin_pattern(origin, cfg.allow_credentials, plugin_id)?;
    }

    if cfg.allowed_methods.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': allowed_methods cannot be empty"
        )));
    }
    for method in &cfg.allowed_methods {
        if !is_valid_http_method(method) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid HTTP method token '{method}' in allowed_methods"
            )));
        }
    }

    for header in &cfg.allowed_headers {
        if header.trim() == "*" && cfg.allow_credentials {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': wildcard '*' in allowed_headers is forbidden when allow_credentials is true"
            )));
        }
        if !is_valid_header_name(header) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid HTTP header name '{header}' in allowed_headers"
            )));
        }
    }

    if cfg.max_age_secs > 86400 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': max_age_secs ({}) exceeds maximum limit of 86,400s (24 hours)",
            cfg.max_age_secs
        )));
    }

    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_config() {
        let valid = json!({
            "allowed_origins": ["https://app.velda.io", "https://*.internal"],
            "allowed_methods": ["GET", "POST", "OPTIONS"],
            "allowed_headers": ["Content-Type", "Authorization"],
            "allow_credentials": true,
            "max_age_secs": 3600
        });
        assert!(validate_cors_preflight_config("cors", &valid).is_ok());

        let invalid_cases = [
            json!({
                "allowed_origins": ["*"],
                "allowed_methods": ["GET"],
                "allowed_headers": ["Content-Type"],
                "allow_credentials": true,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["null"],
                "allowed_methods": ["GET"],
                "allowed_headers": ["Content-Type"],
                "allow_credentials": true,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["https://example.com/api"],
                "allowed_methods": ["GET"],
                "allowed_headers": [],
                "allow_credentials": false,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["https://example.*"],
                "allowed_methods": ["GET"],
                "allowed_headers": [],
                "allow_credentials": false,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["https://example.com"],
                "allowed_methods": ["BAD METHOD"],
                "allowed_headers": [],
                "allow_credentials": false,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["https://example.com"],
                "allowed_methods": ["GET"],
                "allowed_headers": ["Bad: Header"],
                "allow_credentials": false,
                "max_age_secs": 3600
            }),
            json!({
                "allowed_origins": ["https://example.com"],
                "allowed_methods": ["GET"],
                "allowed_headers": [],
                "allow_credentials": false,
                "max_age_secs": 100_000
            }),
            json!({ "allowed_origins": ["https://example.com"] }),
        ];

        for case in &invalid_cases {
            assert!(
                validate_cors_preflight_config("cors", case).is_err(),
                "expected error for {case}"
            );
        }
    }
}
