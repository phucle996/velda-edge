use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HstsConfig {
    pub enable: bool,
    pub max_age_secs: u64,
    pub include_subdomains: bool,
    pub preload: bool,
}

impl Default for HstsConfig {
    fn default() -> Self {
        Self {
            enable: true,
            max_age_secs: 31_536_000,
            include_subdomains: true,
            preload: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityHeadersConfig {
    pub hsts: HstsConfig,
    pub frame_options: String,
    pub content_type_nosniff: bool,
    pub referrer_policy: String,
    pub content_security_policy: Option<String>,
    pub permissions_policy: Option<String>,
    pub cross_origin_opener_policy: Option<String>,
    pub cross_origin_embedder_policy: Option<String>,
    pub cross_origin_resource_policy: Option<String>,
    pub cross_domain_policies: Option<String>,
    pub xss_protection: Option<String>,
}

const REQUIRED_HEADER_KEYS: &[&str] = &[
    "hsts",
    "frame_options",
    "content_type_nosniff",
    "referrer_policy",
    "content_security_policy",
    "permissions_policy",
    "cross_origin_opener_policy",
    "cross_origin_embedder_policy",
    "cross_origin_resource_policy",
    "cross_domain_policies",
    "xss_protection",
];

pub fn validate_security_headers_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<SecurityHeadersConfig, PluginError> {
    let obj = config_val.as_object().ok_or_else(|| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}': security_headers config must be a JSON object"
        ))
    })?;

    for &key in REQUIRED_HEADER_KEYS {
        if !obj.contains_key(key) {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': missing required explicit configuration key '{key}'. All 11 security headers must be explicitly declared (declare 'none' or null to omit)"
            )));
        }
    }

    let cfg: SecurityHeadersConfig = serde_json::from_value(config_val.clone()).map_err(|e| {
        PluginError::Config(format!(
            "Plugin '{plugin_id}' has malformed security_headers config: {e}"
        ))
    })?;

    if cfg.hsts.enable && cfg.hsts.max_age_secs == 0 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': hsts is enabled but max_age_secs is 0"
        )));
    }

    let fo_upper = cfg.frame_options.trim().to_ascii_uppercase();
    match fo_upper.as_str() {
        "DENY" | "SAMEORIGIN" | "NONE" => {}
        other => {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid frame_options '{other}' (expected 'DENY', 'SAMEORIGIN', or 'none')"
            )));
        }
    }

    let rp_lower = cfg.referrer_policy.trim().to_ascii_lowercase();
    match rp_lower.as_str() {
        "no-referrer"
        | "no-referrer-when-downgrade"
        | "origin"
        | "origin-when-cross-origin"
        | "same-origin"
        | "strict-origin"
        | "strict-origin-when-cross-origin"
        | "unsafe-url"
        | "none" => {}
        other => {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': invalid referrer_policy '{other}'"
            )));
        }
    }

    if let Some(ref coop) = cfg.cross_origin_opener_policy {
        let coop_lower = coop.trim().to_ascii_lowercase();
        match coop_lower.as_str() {
            "same-origin" | "same-origin-allow-popups" | "unsafe-none" | "none" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid cross_origin_opener_policy '{other}' (expected 'same-origin', 'same-origin-allow-popups', 'unsafe-none', or 'none')"
                )));
            }
        }
    }

    if let Some(ref coep) = cfg.cross_origin_embedder_policy {
        let coep_lower = coep.trim().to_ascii_lowercase();
        match coep_lower.as_str() {
            "require-corp" | "credentialless" | "unsafe-none" | "none" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid cross_origin_embedder_policy '{other}' (expected 'require-corp', 'credentialless', 'unsafe-none', or 'none')"
                )));
            }
        }
    }

    if let Some(ref corp) = cfg.cross_origin_resource_policy {
        let corp_lower = corp.trim().to_ascii_lowercase();
        match corp_lower.as_str() {
            "same-origin" | "same-site" | "cross-origin" | "none" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid cross_origin_resource_policy '{other}' (expected 'same-origin', 'same-site', 'cross-origin', or 'none')"
                )));
            }
        }
    }

    if let Some(ref xpd) = cfg.cross_domain_policies {
        let xpd_lower = xpd.trim().to_ascii_lowercase();
        match xpd_lower.as_str() {
            "none" | "master-only" | "by-content-type" | "by-ftp-filename" | "all" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid cross_domain_policies '{other}' (expected 'none', 'master-only', 'by-content-type', 'by-ftp-filename', or 'all')"
                )));
            }
        }
    }

    if let Some(ref xxss) = cfg.xss_protection {
        let xxss_trimmed = xxss.trim();
        match xxss_trimmed {
            "0" | "1" | "1; mode=block" | "none" | "NONE" => {}
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid xss_protection '{other}' (expected '0', '1', '1; mode=block', or 'none')"
                )));
            }
        }
    }

    Ok(cfg)
}
