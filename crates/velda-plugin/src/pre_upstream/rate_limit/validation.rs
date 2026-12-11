use serde::{Deserialize, Serialize};

use crate::error::PluginError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitAlgorithm {
    #[default]
    TokenBucket,
    SlidingWindow,
    FixedWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyStrategy {
    ClientIp,
    Header,
    Route,
    #[default]
    Priority,
    Composite,
    Hierarchical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackBehavior {
    #[default]
    Memory,
    Allow,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimitConfig {
    #[serde(default)]
    pub algorithm: RateLimitAlgorithm,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etp_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etp_kind: Option<String>,

    #[serde(default = "default_rate_per_second")]
    pub rate_per_second: u64,

    #[serde(default = "default_burst_capacity")]
    pub burst_capacity: u64,

    #[serde(default = "default_overdraft_percent")]
    pub overdraft_percent: u8,

    #[serde(default)]
    pub key_strategy: KeyStrategy,

    #[serde(default)]
    pub key_headers: Vec<String>,

    #[serde(default)]
    pub fallback_behavior: FallbackBehavior,

    #[serde(default = "default_key_prefix")]
    pub key_prefix: String,

    #[serde(default = "default_sync_interval_ms")]
    pub sync_interval_ms: u64,

    #[serde(default = "default_max_entries")]
    pub max_entries: usize,

    #[serde(default = "default_task_weight")]
    pub task_weight: u32,
}

fn default_rate_per_second() -> u64 {
    1000
}

fn default_burst_capacity() -> u64 {
    1000
}

fn default_overdraft_percent() -> u8 {
    5
}

fn default_key_prefix() -> String {
    "velda:rl:".to_string()
}

fn default_sync_interval_ms() -> u64 {
    200
}

fn default_max_entries() -> usize {
    65_536
}

pub(super) const MAX_ALLOWED_ENTRIES: usize = 4_194_304;

fn default_task_weight() -> u32 {
    20
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            algorithm: RateLimitAlgorithm::TokenBucket,
            etp_id: None,
            etp_kind: None,
            rate_per_second: default_rate_per_second(),
            burst_capacity: default_burst_capacity(),
            overdraft_percent: default_overdraft_percent(),
            key_strategy: KeyStrategy::Priority,
            key_headers: Vec::new(),
            fallback_behavior: FallbackBehavior::Memory,
            key_prefix: default_key_prefix(),
            sync_interval_ms: default_sync_interval_ms(),
            max_entries: default_max_entries(),
            task_weight: default_task_weight(),
        }
    }
}

pub(crate) fn validate_rate_limit_config(
    raw: &serde_json::Value,
) -> Result<RateLimitConfig, PluginError> {
    let mut cfg: RateLimitConfig = serde_json::from_value(raw.clone())
        .map_err(|e| PluginError::Config(format!("Invalid rate_limit config: {e}")))?;

    if cfg.rate_per_second == 0 {
        return Err(PluginError::Config(
            "rate_limit 'rate_per_second' must be >= 1".to_string(),
        ));
    }
    if cfg.burst_capacity == 0 {
        return Err(PluginError::Config(
            "rate_limit 'burst_capacity' must be >= 1".to_string(),
        ));
    }
    if cfg.overdraft_percent > 100 {
        return Err(PluginError::Config(format!(
            "rate_limit 'overdraft_percent' ({}) must be in 0..=100",
            cfg.overdraft_percent
        )));
    }
    if !(10..=60_000).contains(&cfg.sync_interval_ms) {
        return Err(PluginError::Config(format!(
            "rate_limit 'sync_interval_ms' ({}) must be in 10..=60000",
            cfg.sync_interval_ms
        )));
    }
    if cfg.max_entries < 64 || cfg.max_entries > MAX_ALLOWED_ENTRIES {
        return Err(PluginError::Config(format!(
            "rate_limit 'max_entries' ({}) must be in 64..={MAX_ALLOWED_ENTRIES}",
            cfg.max_entries
        )));
    }

    if let Some(ref etp_id) = cfg.etp_id {
        let trimmed = etp_id.trim();
        if trimmed.is_empty() {
            return Err(PluginError::Config(
                "rate_limit 'etp_id' cannot be blank when specified; omit or set null for local-only mode".to_string(),
            ));
        }
        cfg.etp_id = Some(trimmed.to_string());
    }

    cfg.key_headers.retain(|s| !s.trim().is_empty());
    if matches!(
        cfg.key_strategy,
        KeyStrategy::Header | KeyStrategy::Composite | KeyStrategy::Hierarchical
    ) && cfg.key_headers.is_empty()
    {
        return Err(PluginError::Config(format!(
            "rate_limit key_strategy '{:?}' requires non-empty 'key_headers'",
            cfg.key_strategy
        )));
    }

    cfg.key_prefix = cfg.key_prefix.trim().to_string();
    if cfg.key_prefix.is_empty() {
        cfg.key_prefix = default_key_prefix();
    }

    if cfg.etp_id.is_none() {
        cfg.task_weight = 0;
    } else if cfg.task_weight > 100 {
        return Err(PluginError::Config(format!(
            "rate_limit 'task_weight' ({}) must be in 0..=100",
            cfg.task_weight
        )));
    }

    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_config() {
        let legacy = serde_json::json!({
            "backend": "redis",
            "redis_url": "redis://127.0.0.1:6379",
            "rate_per_second": 100
        });
        assert!(validate_rate_limit_config(&legacy).is_err());

        let valid_local = serde_json::json!({
            "algorithm": "token_bucket",
            "rate_per_second": 500,
            "burst_capacity": 1000,
            "overdraft_percent": 5,
            "key_strategy": "hierarchical",
            "key_headers": ["x-tenant-id", "x-api-key", "client_ip"]
        });
        let parsed = validate_rate_limit_config(&valid_local).unwrap();
        assert_eq!(parsed.task_weight, 0);
        assert_eq!(parsed.key_strategy, KeyStrategy::Hierarchical);

        let valid_etp = serde_json::json!({
            "etp_id": "pg-rl-sot",
            "rate_per_second": 500,
            "burst_capacity": 1000,
            "key_strategy": "composite",
            "key_headers": ["x-tenant-id", "client_ip"],
            "fallback_behavior": "memory",
            "sync_interval_ms": 150
        });
        let parsed_etp = validate_rate_limit_config(&valid_etp).unwrap();
        assert_eq!(parsed_etp.etp_id.as_deref(), Some("pg-rl-sot"));
        assert_eq!(parsed_etp.task_weight, 20);

        let too_large = serde_json::json!({
            "max_entries": MAX_ALLOWED_ENTRIES + 1
        });
        assert!(validate_rate_limit_config(&too_large).is_err());
    }
}
