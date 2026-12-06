use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HeaderMutationConfig {
    #[serde(default)]
    pub(super) remove_headers: Vec<String>,
    #[serde(default)]
    pub(super) set_headers: HashMap<String, String>,
    #[serde(default)]
    pub(super) append_headers: HashMap<String, String>,
}

fn is_valid_header_name(h: &str) -> Result<(), &'static str> {
    if h.is_empty() {
        return Err("header name cannot be empty");
    }
    if h.len() > 256 {
        return Err("header name exceeds maximum length of 256 bytes");
    }
    if h.starts_with(' ') || h.ends_with(' ') || h.starts_with('\t') || h.ends_with('\t') {
        return Err("header name contains leading or trailing whitespace");
    }
    if h.starts_with(':') {
        return Err("pseudo-headers starting with ':' are forbidden");
    }
    let all_tchar = h.bytes().all(|b| {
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
    });
    if !all_tchar {
        return Err("header name contains invalid RFC 9110 tchar characters");
    }
    Ok(())
}

fn is_valid_header_value(v: &str) -> Result<(), &'static str> {
    if v.len() > 8192 {
        return Err("header value exceeds maximum length of 8192 bytes");
    }
    for b in v.bytes() {
        if b == b'\r' || b == b'\n' {
            return Err("header value contains CRLF control characters");
        }
        if b < 0x20 && b != b'\t' {
            return Err("header value contains illegal ASCII control characters");
        }
        if b == 0x7F {
            return Err("header value contains illegal DEL character (0x7F)");
        }
    }
    Ok(())
}

pub(crate) fn validate_header_mutation_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<HeaderMutationConfig, PluginError> {
    let cfg: HeaderMutationConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete header_mutation config: {e}"
        ))
    })?;

    if cfg.remove_headers.is_empty() && cfg.set_headers.is_empty() && cfg.append_headers.is_empty()
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': header_mutation configuration must declare at least one rule in remove_headers, set_headers, or append_headers"
        )));
    }

    let mut remove_seen = HashSet::new();
    for h in &cfg.remove_headers {
        if let Err(err) = is_valid_header_name(h) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header name '{h}' in remove_headers: {err}"
            )));
        }
        let lower = h.to_ascii_lowercase();
        if !remove_seen.insert(lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate case-insensitive header '{h}' in remove_headers"
            )));
        }
    }

    let mut set_seen = HashSet::new();
    for (k, v) in &cfg.set_headers {
        if let Err(err) = is_valid_header_name(k) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header name '{k}' in set_headers: {err}"
            )));
        }
        if let Err(err) = is_valid_header_value(v) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header value for '{k}' in set_headers: {err}"
            )));
        }
        let lower = k.to_ascii_lowercase();
        if !set_seen.insert(lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate case-insensitive header '{k}' in set_headers"
            )));
        }
    }

    let mut append_seen = HashSet::new();
    for (k, v) in &cfg.append_headers {
        if let Err(err) = is_valid_header_name(k) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header name '{k}' in append_headers: {err}"
            )));
        }
        if let Err(err) = is_valid_header_value(v) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header value for '{k}' in append_headers: {err}"
            )));
        }
        let lower = k.to_ascii_lowercase();
        if !append_seen.insert(lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate case-insensitive header '{k}' in append_headers"
            )));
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
        let valid = json!({
            "remove_headers": ["X-Powered-By", "x-request-id"],
            "set_headers": { "X-Forwarded-Proto": "https", "X-Tag": "$literal" },
            "append_headers": { "X-Trace-Hops": "edge-1" }
        });
        assert!(validate_header_mutation_config("mut_ok", &valid).is_ok());

        for bad in [
            json!({}),
            json!({ "remove_headers": [], "set_headers": {}, "append_headers": {} }),
            json!({ "remove_headers": ["Invalid: Name"] }),
            json!({ "remove_headers": [" X-Spaced"] }),
            json!({ "set_headers": { ":path": "/evil" } }),
            json!({ "set_headers": { "X-Bad": "val\r\nEvil: 1" } }),
            json!({ "set_headers": { "X-Bad": "val\u{0000}" } }),
            json!({ "set_headers": { "X-Ok": "1" }, "extra": true }),
        ] {
            assert!(validate_header_mutation_config("mut_bad", &bad).is_err());
        }
    }
}
