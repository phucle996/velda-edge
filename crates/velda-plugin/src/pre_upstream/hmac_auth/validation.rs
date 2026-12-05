use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HmacCredentialConfig {
    pub access_key_id: String,
    pub secret_key: String,
    pub consumer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HmacAuthConfig {
    pub access_key_header: String,
    pub signature_header: String,
    pub signature_algorithm: String,
    pub signature_encoding: String,
    pub timestamp_header: String,
    pub clock_skew_seconds: u64,
    pub signed_headers: Vec<String>,
    pub validate_request_body: bool,
    pub content_sha256_header: String,
    pub nonce_header: String,
    pub enforce_nonce: bool,
    pub credentials: Vec<HmacCredentialConfig>,
}

fn is_valid_header_name(h: &str) -> bool {
    if h.is_empty() || h.len() > 256 || h.starts_with(':') {
        return false;
    }
    if h.starts_with(' ') || h.ends_with(' ') || h.starts_with('\t') || h.ends_with('\t') {
        return false;
    }
    h.bytes().all(|b| {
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

pub fn validate_hmac_auth_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<HmacAuthConfig, PluginError> {
    let mut cfg: HmacAuthConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed or incomplete hmac_auth config: {e}"
        ))
    })?;

    let headers_to_check = [
        ("access_key_header", &cfg.access_key_header),
        ("signature_header", &cfg.signature_header),
        ("timestamp_header", &cfg.timestamp_header),
        ("content_sha256_header", &cfg.content_sha256_header),
        ("nonce_header", &cfg.nonce_header),
    ];

    for (field, hname) in headers_to_check {
        if !is_valid_header_name(hname) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': field '{field}' contains invalid RFC 9110 header name '{hname}'"
            )));
        }
    }

    let algo = cfg.signature_algorithm.trim().to_ascii_lowercase();
    if algo != "hmac-sha256" && algo != "hmac-sha512" {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': signature_algorithm '{}' is invalid; strictly 'hmac-sha256' or 'hmac-sha512' are supported",
            cfg.signature_algorithm
        )));
    }
    cfg.signature_algorithm = algo;

    let enc = cfg.signature_encoding.trim().to_ascii_lowercase();
    if enc != "hex" && enc != "base64" {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': signature_encoding '{}' is invalid; strictly 'hex' or 'base64' are supported",
            cfg.signature_encoding
        )));
    }
    cfg.signature_encoding = enc;

    if cfg.clock_skew_seconds == 0 || cfg.clock_skew_seconds > 86400 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': clock_skew_seconds must be between 1 and 86400 (got {})",
            cfg.clock_skew_seconds
        )));
    }

    if cfg.signed_headers.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': signed_headers list cannot be empty (must at least include timestamp_header)"
        )));
    }

    let mut signed_set = HashSet::with_capacity(cfg.signed_headers.len());
    for (idx, h) in cfg.signed_headers.iter().enumerate() {
        let h_lower = h.trim().to_ascii_lowercase();
        if !is_valid_header_name(&h_lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': signed_headers at index {idx} contains invalid header name '{h}'"
            )));
        }
        if !signed_set.insert(h_lower) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate header '{h}' detected in signed_headers"
            )));
        }
    }

    let ts_canonical = cfg.timestamp_header.trim().to_ascii_lowercase();
    if !signed_set.contains(&ts_canonical) {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': timestamp_header '{ts_canonical}' must be included in signed_headers to prevent replay attacks"
        )));
    }

    if cfg.enforce_nonce {
        let nonce_canonical = cfg.nonce_header.trim().to_ascii_lowercase();
        if !signed_set.contains(&nonce_canonical) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': nonce_header '{nonce_canonical}' must be included in signed_headers when enforce_nonce is true"
            )));
        }
    }

    if cfg.credentials.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': credentials list cannot be empty (at least one credential pair is required)"
        )));
    }

    let mut key_ids = HashSet::with_capacity(cfg.credentials.len());
    for (idx, cred) in cfg.credentials.iter_mut().enumerate() {
        let kid = cred.access_key_id.trim().to_string();
        if kid.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': credentials at index {idx} has empty access_key_id"
            )));
        }
        if !key_ids.insert(kid.clone()) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': duplicate access_key_id '{kid}' in credentials at index {idx}"
            )));
        }
        if cred.access_key_id.len() != kid.len() {
            cred.access_key_id = kid.clone();
        }

        if cred.secret_key.len() < 16 || cred.secret_key.trim().len() < 16 {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': secret_key for access_key_id '{kid}' must be at least 16 characters for cryptographic safety"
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
    fn test_valid_hmac_config_normalizes_case() {
        let val = json!({
            "access_key_header": "x-access-key-id",
            "signature_header": "x-signature",
            "signature_algorithm": "HMAC-SHA512",
            "signature_encoding": "BASE64",
            "timestamp_header": "x-timestamp",
            "clock_skew_seconds": 60,
            "signed_headers": ["host", "x-timestamp", "x-nonce"],
            "validate_request_body": true,
            "content_sha256_header": "x-content-sha256",
            "nonce_header": "x-nonce",
            "enforce_nonce": true,
            "credentials": [
                {
                    "access_key_id": "client_vnpay_01",
                    "secret_key": "sec_0123456789abcdef0123456789",
                    "consumer_id": "vnpay-partner"
                }
            ]
        });

        let cfg = validate_hmac_auth_config("hmac_test", &val).unwrap();
        assert_eq!(cfg.signature_algorithm, "hmac-sha512");
        assert_eq!(cfg.signature_encoding, "base64");
        assert_eq!(cfg.clock_skew_seconds, 60);
        assert_eq!(cfg.credentials.len(), 1);
    }

    #[test]
    fn test_missing_timestamp_in_signed_headers() {
        let val = json!({
            "access_key_header": "x-access-key-id",
            "signature_header": "x-signature",
            "signature_algorithm": "hmac-sha256",
            "signature_encoding": "hex",
            "timestamp_header": "x-timestamp",
            "clock_skew_seconds": 60,
            "signed_headers": ["host", "x-nonce"],
            "validate_request_body": true,
            "content_sha256_header": "x-content-sha256",
            "nonce_header": "x-nonce",
            "enforce_nonce": false,
            "credentials": [
                {
                    "access_key_id": "client_01",
                    "secret_key": "sec_0123456789abcdef0123456789"
                }
            ]
        });

        let res = validate_hmac_auth_config("hmac_test", &val);
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("timestamp_header"));
    }

    #[test]
    fn test_secret_key_too_short() {
        let val = json!({
            "access_key_header": "x-access-key-id",
            "signature_header": "x-signature",
            "signature_algorithm": "hmac-sha256",
            "signature_encoding": "hex",
            "timestamp_header": "x-timestamp",
            "clock_skew_seconds": 60,
            "signed_headers": ["x-timestamp"],
            "validate_request_body": false,
            "content_sha256_header": "x-content-sha256",
            "nonce_header": "x-nonce",
            "enforce_nonce": false,
            "credentials": [
                {
                    "access_key_id": "client_01",
                    "secret_key": "short_key"
                }
            ]
        });

        let res = validate_hmac_auth_config("hmac_test", &val);
        assert!(res.is_err());
        assert!(
            res.unwrap_err()
                .to_string()
                .contains("at least 16 characters")
        );
    }

    #[test]
    fn test_unknown_fields_rejected() {
        let val = json!({
            "access_key_header": "x-access-key-id",
            "signature_header": "x-signature",
            "signature_algorithm": "hmac-sha256",
            "signature_encoding": "hex",
            "timestamp_header": "x-timestamp",
            "clock_skew_seconds": 60,
            "signed_headers": ["x-timestamp"],
            "validate_request_body": false,
            "content_sha256_header": "x-content-sha256",
            "nonce_header": "x-nonce",
            "enforce_nonce": false,
            "credentials": [
                {
                    "access_key_id": "client_01",
                    "secret_key": "sec_0123456789abcdef0123456789"
                }
            ],
            "unexpected": true
        });
        let res = validate_hmac_auth_config("hmac_unknown", &val);
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("unknown field"));
    }
}
