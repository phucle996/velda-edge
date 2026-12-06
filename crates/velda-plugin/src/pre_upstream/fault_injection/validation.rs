use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use velda_core::InternalStatus;

use crate::error::PluginError;

const DEFAULT_MAX_OVERRIDE_DELAY_MS: u64 = 5_000;

#[inline]
const fn default_max_override_delay_ms() -> u64 {
    DEFAULT_MAX_OVERRIDE_DELAY_MS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FaultInjectionDelayConfig {
    pub(super) enabled: bool,
    pub(super) fixed_delay_ms: u64,
    pub(super) percentage: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FaultInjectionAbortConfig {
    pub(super) enabled: bool,
    pub(super) internal_status: String,
    pub(super) percentage: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FaultHeaderMatchConfig {
    pub(super) name: String,
    pub(super) exact_match: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FaultScopeConfig {
    #[serde(default)]
    pub(super) client_ips: Vec<String>,
    #[serde(default)]
    pub(super) header_match: Option<FaultHeaderMatchConfig>,
    #[serde(default)]
    pub(super) allow_header_override: bool,
    #[serde(default = "default_max_override_delay_ms")]
    pub(super) max_override_delay_ms: u64,
}

impl Default for FaultScopeConfig {
    fn default() -> Self {
        Self {
            client_ips: Vec::new(),
            header_match: None,
            allow_header_override: false,
            max_override_delay_ms: DEFAULT_MAX_OVERRIDE_DELAY_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FaultInjectionConfig {
    #[serde(default)]
    pub(super) scope: FaultScopeConfig,
    pub(super) delay: FaultInjectionDelayConfig,
    pub(super) abort: FaultInjectionAbortConfig,
}

pub(crate) fn validate_fault_injection_config(
    plugin_id: &str,
    config_val: &serde_json::Value,
) -> Result<FaultInjectionConfig, PluginError> {
    let mut cfg: FaultInjectionConfig =
        serde_json::from_value(config_val.clone()).map_err(|e| {
            PluginError::Config(format!(
                "Plugin '{plugin_id}' has malformed or incomplete fault_injection config: {e}"
            ))
        })?;

    if !cfg.delay.enabled && !cfg.abort.enabled && !cfg.scope.allow_header_override {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': fault_injection configuration must enable at least delay, abort, or allow_header_override"
        )));
    }

    if cfg.scope.max_override_delay_ms == 0 || cfg.scope.max_override_delay_ms > 60_000 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': scope.max_override_delay_ms ({}) must be between 1 and 60,000ms",
            cfg.scope.max_override_delay_ms
        )));
    }

    if cfg.scope.allow_header_override
        && cfg.scope.client_ips.is_empty()
        && cfg.scope.header_match.is_none()
    {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': allow_header_override cannot be enabled without scoping; declare client_ips or header_match to prevent unauthorized denial-of-service"
        )));
    }

    for ip_str in &cfg.scope.client_ips {
        let s = ip_str.trim();
        if s.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': scope.client_ips contains an empty entry"
            )));
        }
        if let Some((ip_part, prefix_part)) = s.split_once('/') {
            let ip: IpAddr = ip_part.trim().parse().map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid IP '{ip_part}' in scope.client_ips: {e}"
                ))
            })?;
            let prefix: u8 = prefix_part.trim().parse().map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid prefix '{prefix_part}' in scope.client_ips: {e}"
                ))
            })?;
            let max_prefix = if ip.is_ipv4() { 32 } else { 128 };
            if prefix > max_prefix {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': prefix {prefix} exceeds maximum of {max_prefix} for '{s}'"
                )));
            }
        } else {
            s.parse::<IpAddr>().map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid IP address '{s}' in scope.client_ips: {e}"
                ))
            })?;
        }
    }

    if let Some(hm) = &cfg.scope.header_match {
        if hm.name.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': scope.header_match.name cannot be empty"
            )));
        }
        if hm.name.starts_with(':') {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': scope.header_match.name cannot be a pseudo-header ('{}')",
                hm.name
            )));
        }
        let all_tchar = hm.name.bytes().all(|b| {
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
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': scope.header_match.name '{}' contains invalid characters",
                hm.name
            )));
        }
    }

    if cfg.delay.percentage > 100 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': delay.percentage ({}) must be between 0 and 100",
            cfg.delay.percentage
        )));
    }
    if cfg.delay.enabled {
        if cfg.delay.fixed_delay_ms == 0 || cfg.delay.fixed_delay_ms > 60_000 {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': delay.fixed_delay_ms ({}) must be between 1 and 60,000ms",
                cfg.delay.fixed_delay_ms
            )));
        }
        if cfg.delay.percentage == 0 && !cfg.scope.allow_header_override {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': delay.enabled is true but delay.percentage is 0"
            )));
        }
    }

    if cfg.abort.percentage > 100 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': abort.percentage ({}) must be between 0 and 100",
            cfg.abort.percentage
        )));
    }

    let trimmed_status = cfg.abort.internal_status.trim();
    if cfg.abort.enabled || !trimmed_status.is_empty() {
        let parsed = InternalStatus::from_name(trimmed_status).ok_or_else(|| {
            PluginError::Config(format!(
                "Plugin '{plugin_id}': abort.internal_status '{}' is not a valid InternalStatus",
                cfg.abort.internal_status
            ))
        })?;
        if !parsed.is_aborted() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': abort.internal_status '{}' is not an aborted fault status",
                cfg.abort.internal_status
            )));
        }
        cfg.abort.internal_status = parsed.as_str().to_string();
    } else if cfg.scope.allow_header_override {
        cfg.abort.internal_status = InternalStatus::ServiceUnavailable.as_str().to_string();
    }

    if cfg.abort.enabled && cfg.abort.percentage == 0 && !cfg.scope.allow_header_override {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}': abort.enabled is true but abort.percentage is 0"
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
            "scope": {
                "client_ips": ["10.0.0.0/8", "192.168.1.1"],
                "header_match": { "name": "x-chaos-test", "exact_match": "enabled" },
                "allow_header_override": true,
                "max_override_delay_ms": 3000
            },
            "delay": { "enabled": true, "fixed_delay_ms": 100, "percentage": 10 },
            "abort": { "enabled": true, "internal_status": "service_unavailable", "percentage": 2 }
        });
        let cfg = validate_fault_injection_config("fault_ok", &valid).unwrap();
        assert_eq!(cfg.abort.internal_status, "service_unavailable");

        for bad in [
            json!({
                "scope": { "allow_header_override": true },
                "delay": { "enabled": true, "fixed_delay_ms": 100, "percentage": 10 },
                "abort": { "enabled": false, "internal_status": "service_unavailable", "percentage": 0 }
            }),
            json!({
                "delay": { "enabled": false, "fixed_delay_ms": 0, "percentage": 0 },
                "abort": { "enabled": true, "internal_status": "completed", "percentage": 10 }
            }),
            json!({
                "delay": { "enabled": true, "fixed_delay_ms": 120_000, "percentage": 10 },
                "abort": { "enabled": false, "internal_status": "service_unavailable", "percentage": 0 }
            }),
            json!({
                "delay": { "enabled": false, "fixed_delay_ms": 0, "percentage": 0 },
                "abort": { "enabled": false, "internal_status": "service_unavailable", "percentage": 0 }
            }),
            json!({
                "delay": { "enabled": true, "fixed_delay_ms": 100, "percentage": 10, "extra": true },
                "abort": { "enabled": false, "internal_status": "service_unavailable", "percentage": 0 }
            }),
        ] {
            assert!(validate_fault_injection_config("fault_bad", &bad).is_err());
        }
    }
}
