use std::collections::HashSet;

use http::StatusCode;
use http::header::{HeaderName, HeaderValue};

use super::config::{RequestTerminationConfig, is_bodyless_status};
use crate::error::PluginError;

const MAX_HEADER_NAME_LEN: usize = 256;
const MAX_HEADER_VALUE_LEN: usize = 8192;

fn validate_header_name(plugin_id: &str, name: &str) -> Result<(), PluginError> {
    if name.is_empty() || name.len() > MAX_HEADER_NAME_LEN {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': header name '{name}' must be 1..={MAX_HEADER_NAME_LEN} bytes"
        )));
    }
    if name.starts_with([' ', '\t']) || name.ends_with([' ', '\t']) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': header name '{name}' must not have leading or trailing whitespace"
        )));
    }
    if name.starts_with(':') {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': pseudo-header '{name}' is forbidden"
        )));
    }
    if HeaderName::from_bytes(name.as_bytes()).is_err() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': invalid RFC 9110 header name '{name}'"
        )));
    }
    Ok(())
}

fn validate_header_value(plugin_id: &str, field: &str, value: &str) -> Result<(), PluginError> {
    if value.len() > MAX_HEADER_VALUE_LEN {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': value for '{field}' exceeds {MAX_HEADER_VALUE_LEN} bytes"
        )));
    }
    if value
        .bytes()
        .any(|b| b == b'\r' || b == b'\n' || (b < 0x20 && b != b'\t') || b == 0x7F)
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': value for '{field}' contains illegal control characters"
        )));
    }
    if HeaderValue::from_str(value).is_err() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': invalid HTTP header value for '{field}'"
        )));
    }
    Ok(())
}

fn is_forbidden_response_header(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "content-length"
            | "content-type"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "proxy-connection"
            | "upgrade"
            | "te"
            | "trailer"
            | "x-request-id"
    )
}

pub(super) fn validate_config_fields(
    plugin_id: &str,
    cfg: &RequestTerminationConfig,
) -> Result<(), PluginError> {
    if !(200..=599).contains(&cfg.status_code) || StatusCode::from_u16(cfg.status_code).is_err() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': status_code ({}) must be a valid HTTP status in 200..=599",
            cfg.status_code
        )));
    }

    if is_bodyless_status(cfg.status_code) {
        if !cfg.body.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': status_code {} cannot carry a response body",
                cfg.status_code
            )));
        }
        if !cfg.content_type.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': status_code {} cannot declare content_type",
                cfg.status_code
            )));
        }
    } else if cfg.body.is_empty() {
        if !cfg.content_type.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': content_type must be empty when body is empty"
            )));
        }
    } else {
        if cfg.content_type.trim().is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': content_type is required when body is non-empty"
            )));
        }
        validate_header_value(plugin_id, "content_type", &cfg.content_type)?;
    }

    let mut seen_lower = HashSet::with_capacity(cfg.headers.len());
    for (name, value) in &cfg.headers {
        validate_header_name(plugin_id, name)?;
        let lower = name.to_ascii_lowercase();
        if is_forbidden_response_header(&lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': header '{name}' is managed by Velda Edge or forbidden"
            )));
        }
        if !seen_lower.insert(lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate header '{name}' (case-insensitive)"
            )));
        }
        validate_header_value(plugin_id, name, value)?;
    }

    Ok(())
}

pub(crate) fn validate_request_termination_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<RequestTerminationConfig, PluginError> {
    let cfg: RequestTerminationConfig =
        serde_json::from_value(config_val.clone()).map_err(|e| {
            PluginError::Config(format!(
                "Plugin '{plugin_id}' has malformed or incomplete request_termination config: {e}"
            ))
        })?;

    validate_config_fields(plugin_id, &cfg)?;
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_config() {
        for valid in [
            json!({ "status_code": 503, "body": "{\"error\":\"down\"}", "content_type": "application/json", "headers": { "Retry-After": "300" } }),
            json!({ "status_code": 204, "body": "", "content_type": "", "headers": {} }),
        ] {
            assert!(validate_request_termination_config("term_ok", &valid).is_ok());
        }

        for bad in [
            json!({ "status_code": 503, "body": "down", "content_type": "text/plain", "headers": {}, "extra": true }),
            json!({ "status_code": 404 }),
            json!({ "status_code": 600, "body": "", "content_type": "", "headers": {} }),
            json!({ "status_code": 204, "body": "nope", "content_type": "text/plain", "headers": {} }),
            json!({ "status_code": 200, "body": "ok", "content_type": "", "headers": {} }),
            json!({ "status_code": 301, "body": "", "content_type": "text/plain", "headers": {} }),
            json!({ "status_code": 403, "body": "no", "content_type": "text/plain", "headers": { "content-length": "2" } }),
            json!({ "status_code": 503, "body": "", "content_type": "", "headers": { "Retry-After": "60", "retry-after": "120" } }),
        ] {
            assert!(validate_request_termination_config("term_bad", &bad).is_err());
        }
    }
}
