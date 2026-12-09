use serde_json::Value;

use crate::custom::serverless_invoke::config::{
    MAX_ALLOWED_BODY_BYTES, MAX_ASYNC_QUEUE_CAPACITY, MAX_TIMEOUT_MS, MIN_RESPONSE_BODY_BYTES,
    MIN_TIMEOUT_MS, ServerlessInvokeConfig,
};
use crate::error::PluginError;

const REQUIRED_KEYS: &[&str] = &[
    "etp_id",
    "task_weight",
    "run_in_background",
    "function_name",
    "qualifier",
    "path_override",
    "invocation_mode",
    "payload_format",
    "timeout_ms",
    "max_request_body_bytes",
    "max_response_body_bytes",
    "forward_request_body",
    "forward_headers",
    "strip_headers",
    "extra_headers",
    "fallback_behavior",
    "async_queue_capacity",
];

pub fn validate_serverless_invoke_config(
    plugin_id: &str,
    config: &mut Value,
) -> Result<(), PluginError> {
    let Some(obj) = config.as_object_mut() else {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' config must be a JSON object"
        )));
    };

    for &key in REQUIRED_KEYS {
        if !obj.contains_key(key) {
            return Err(PluginError::Config(format!(
                "serverless_invoke plugin '{plugin_id}' is missing required field '{key}'"
            )));
        }
    }

    if let Some(etp_id) = obj.get("etp_id").and_then(|v| v.as_str()) {
        let trimmed = etp_id.trim().to_string();
        obj.insert("etp_id".to_string(), Value::String(trimmed));
    }

    if let Some(hdrs) = obj.get("extra_headers")
        && let Some(map) = hdrs.as_object()
    {
        let mut pairs = Vec::with_capacity(map.len());
        for (k, v) in map {
            let Some(vs) = v.as_str() else {
                return Err(PluginError::Config(format!(
                    "serverless_invoke plugin '{plugin_id}' extra_headers['{k}'] must be a string"
                )));
            };
            pairs.push(serde_json::json!([k, vs]));
        }
        obj.insert("extra_headers".to_string(), Value::Array(pairs));
    }

    let parsed: ServerlessInvokeConfig = serde_json::from_value(config.clone())
        .map_err(|e| PluginError::Config(format!("serverless_invoke plugin '{plugin_id}': {e}")))?;

    if parsed.task_weight > crate::task::MAX_TASK_WEIGHT {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' task_weight {} out of bounds (0..={})",
            parsed.task_weight,
            crate::task::MAX_TASK_WEIGHT
        )));
    }
    if parsed.etp_id.trim().is_empty() {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' requires non-empty 'etp_id'"
        )));
    }
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&parsed.timeout_ms) {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' timeout_ms must be between {MIN_TIMEOUT_MS} and {MAX_TIMEOUT_MS}"
        )));
    }
    if parsed.max_request_body_bytes > MAX_ALLOWED_BODY_BYTES {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' max_request_body_bytes exceeds {MAX_ALLOWED_BODY_BYTES}"
        )));
    }
    if !(MIN_RESPONSE_BODY_BYTES..=MAX_ALLOWED_BODY_BYTES).contains(&parsed.max_response_body_bytes)
    {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' max_response_body_bytes must be between {MIN_RESPONSE_BODY_BYTES} and {MAX_ALLOWED_BODY_BYTES}"
        )));
    }
    if !(1..=MAX_ASYNC_QUEUE_CAPACITY).contains(&parsed.async_queue_capacity) {
        return Err(PluginError::Config(format!(
            "serverless_invoke plugin '{plugin_id}' async_queue_capacity must be between 1 and {MAX_ASYNC_QUEUE_CAPACITY}"
        )));
    }
    if let Some(path) = &parsed.path_override {
        let p = path.trim();
        if !p.is_empty() && !p.starts_with('/') {
            return Err(PluginError::Config(format!(
                "serverless_invoke plugin '{plugin_id}' path_override must start with '/'"
            )));
        }
    }
    for (k, v) in &parsed.extra_headers {
        if k.trim().is_empty()
            || k.contains('\r')
            || k.contains('\n')
            || v.contains('\r')
            || v.contains('\n')
        {
            return Err(PluginError::Config(format!(
                "serverless_invoke plugin '{plugin_id}' has invalid extra_headers entry '{k}'"
            )));
        }
    }

    Ok(())
}
