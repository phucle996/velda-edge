use serde::{Deserialize, Serialize};

use crate::error::PluginError;
use crate::post_response::cors::origin::{is_valid_header_name, validate_origin_pattern};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorsResponseConfig {
    pub allow_origins: Vec<String>,
    pub expose_headers: Vec<String>,
    pub allow_credentials: bool,
}

pub fn validate_cors_response_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<CorsResponseConfig, PluginError> {
    let cfg: CorsResponseConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete cors config: {e}"
        ))
    })?;

    if cfg.allow_origins.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': allow_origins cannot be empty"
        )));
    }

    for origin in &cfg.allow_origins {
        validate_origin_pattern(origin, cfg.allow_credentials, plugin_id)?;
    }

    for h in &cfg.expose_headers {
        if !is_valid_header_name(h) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid header token '{h}' in expose_headers"
            )));
        }
        if cfg.allow_credentials && h.trim() == "*" {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': expose_headers cannot contain '*' when allow_credentials is true (W3C Fetch Spec violation)"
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
    fn validate_cors() {
        let valid = json!({
            "allow_origins": ["https://app.velda.io", "https://*.velda.io"],
            "allow_credentials": true,
            "expose_headers": ["x-request-id", "x-total-count"]
        });
        assert!(validate_cors_response_config("cors", &valid).is_ok());

        for bad in [
            json!({ "allow_origins": ["*"], "allow_credentials": true, "expose_headers": [] }),
            json!({ "allow_origins": ["null"], "allow_credentials": true, "expose_headers": [] }),
            json!({ "allow_origins": ["https://app.velda.io"], "allow_credentials": true, "expose_headers": ["*"] }),
            json!({ "allow_origins": ["https://admin@app.velda.io"], "allow_credentials": false, "expose_headers": [] }),
            json!({ "allow_origins": ["https://app.velda.io"] }),
        ] {
            assert!(validate_cors_response_config("cors", &bad).is_err());
        }
    }
}
