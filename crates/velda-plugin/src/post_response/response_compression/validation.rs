use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseCompressionConfig {
    pub algorithms: Vec<String>,
    pub min_length_bytes: usize,
    pub gzip_level: u32,
    pub brotli_level: u32,
    pub zstd_level: i32,
    pub zstd_dict: Option<String>,
    pub content_types: Vec<String>,
}

pub fn validate_response_compression_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<ResponseCompressionConfig, PluginError> {
    let cfg: ResponseCompressionConfig =
        serde_json::from_value(config_val.clone()).map_err(|e| {
            PluginError::Config(format!(
                "Plugin '{plugin_id}' has malformed or incomplete response_compression config: {e}"
            ))
        })?;

    if cfg.algorithms.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': algorithms list cannot be empty"
        )));
    }

    for alg in &cfg.algorithms {
        let alg_lower = alg.trim().to_ascii_lowercase();
        match alg_lower.as_str() {
            "gzip" | "brotli" | "br" | "zstd" | "deflate" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': unsupported compression algorithm '{other}' (expected 'gzip', 'brotli', 'zstd', or 'deflate')"
                )));
            }
        }
    }

    if !(64..=10_485_760).contains(&cfg.min_length_bytes) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': min_length_bytes ({}) must be between 64 and 10,485,760 bytes (10MB)",
            cfg.min_length_bytes
        )));
    }

    if !(1..=9).contains(&cfg.gzip_level) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': gzip_level ({}) must be between 1 and 9",
            cfg.gzip_level
        )));
    }

    if cfg.brotli_level > 11 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': brotli_level ({}) must be between 0 and 11",
            cfg.brotli_level
        )));
    }

    if !(1..=22).contains(&cfg.zstd_level) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': zstd_level ({}) must be between 1 and 22",
            cfg.zstd_level
        )));
    }

    if cfg.content_types.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': content_types list cannot be empty"
        )));
    }

    for ct in &cfg.content_types {
        let trimmed = ct.trim();
        if trimmed.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': content_types cannot contain empty strings"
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
    fn test_valid_response_compression() {
        let val = json!({
            "algorithms": ["zstd", "brotli", "gzip"],
            "min_length_bytes": 256,
            "gzip_level": 1,
            "brotli_level": 2,
            "zstd_level": 1,
            "zstd_dict": null,
            "content_types": ["text/", "application/json", "application/javascript"]
        });
        let res = validate_response_compression_config("compress_1", &val);
        assert!(res.is_ok());
    }

    #[test]
    fn test_unsupported_algorithm_rejected() {
        let val = json!({
            "algorithms": ["snappy"],
            "min_length_bytes": 256,
            "gzip_level": 1,
            "brotli_level": 2,
            "zstd_level": 1,
            "zstd_dict": null,
            "content_types": ["text/"]
        });
        let res = validate_response_compression_config("compress_bad_alg", &val);
        assert!(res.is_err());
        assert!(
            res.unwrap_err()
                .to_string()
                .contains("unsupported compression algorithm")
        );
    }

    #[test]
    fn test_missing_required_fields_rejected() {
        let val = json!({
            "algorithms": ["gzip"]
        });
        let res = validate_response_compression_config("compress_missing", &val);
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("missing field"));
    }
}
