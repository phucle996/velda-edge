use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use velda_plugin::{is_known_plugin_kind, validate_plugin_config, validate_plugin_dependencies};

pub use super::DomainHeader;
use super::{compile_vlda_artifact, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;

pub use velda_plugin::PluginConfig;

const CURRENT_COMPILER_VERSION: u32 = 2;
const TAG_PLUGINS: [u8; 8] = *b"PLUGINS\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledPluginsBundle {
    pub plugins: Vec<PluginConfig>,
    pub background_indices: Vec<u8>,
    pub task_plan: velda_plugin::TaskPlan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsFile {
    pub schema_version: u32,
    pub plugins: Vec<PluginConfig>,
}

pub fn parse_plugins(payload: &[u8]) -> Result<Vec<PluginConfig>, SyncError> {
    let file: PluginsFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "plugins".into(),
            reason: e.to_string(),
        })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "plugins".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file.plugins)
}

pub fn validate_plugins(plugins: &mut [PluginConfig]) -> Result<(), SyncError> {
    if plugins.len() > velda_plugin::MAX_GATEWAY_PLUGINS {
        return Err(SyncError::Validation {
            domain: "plugins".into(),
            reason: format!(
                "Gateway declares {} plugins, exceeding hard u8 arena limit ({})",
                plugins.len(),
                velda_plugin::MAX_GATEWAY_PLUGINS
            ),
        });
    }
    let mut seen_ids = HashSet::with_capacity(plugins.len());

    for plugin in &mut *plugins {
        trim_in_place(&mut plugin.id);
        trim_in_place(&mut plugin.kind);

        if plugin.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: "Plugin ID cannot be empty".into(),
            });
        }

        if !seen_ids.insert(plugin.id.clone()) {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!("Duplicate plugin ID '{}'", plugin.id),
            });
        }

        if plugin.kind.is_empty() {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!("Plugin '{}' kind cannot be empty", plugin.id),
            });
        }

        if !is_known_plugin_kind(&plugin.kind) {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Unknown plugin kind '{}' for plugin '{}'",
                    plugin.kind, plugin.id
                ),
            });
        }

        validate_plugin_config(plugin).map_err(|e| SyncError::Validation {
            domain: "plugins".into(),
            reason: e.to_string(),
        })?;
    }

    validate_plugin_dependencies(plugins).map_err(|e| SyncError::Validation {
        domain: "plugins".into(),
        reason: e.to_string(),
    })?;

    let _ = velda_plugin::plan_tasks_from_configs(plugins).map_err(|e| SyncError::Validation {
        domain: "plugins".into(),
        reason: e.to_string(),
    })?;

    Ok(())
}

pub fn validate_plugins_with_etps(
    plugins: &mut [PluginConfig],
    etps: &[super::etp::EtpSyncConfig],
) -> Result<(), SyncError> {
    validate_plugins(plugins)?;
    super::etp::validate_plugin_etp_references(plugins, etps)?;
    Ok(())
}

pub fn compile_plugins_to_binary(
    plugins: &[PluginConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    let (background_indices, task_plan) =
        velda_plugin::plan_tasks_from_configs(plugins).map_err(|e| SyncError::Validation {
            domain: "plugins".into(),
            reason: e.to_string(),
        })?;
    let bundle = CompiledPluginsBundle {
        plugins: plugins.to_vec(),
        background_indices,
        task_plan,
    };
    compile_vlda_artifact(
        "plugins",
        TAG_PLUGINS,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        0,
        &bundle,
    )
}

pub fn unpack_plugins_bundle_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, CompiledPluginsBundle), SyncError> {
    unpack_vlda_artifact("plugins", TAG_PLUGINS, None, bytes)
}

pub fn unpack_plugins_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<PluginConfig>), SyncError> {
    let (header, bundle) = unpack_plugins_bundle_from_binary(bytes)?;
    Ok((header, bundle.plugins))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_validate() {
        let json = r#"{
            "schema_version": 1,
            "plugins": [
                {
                    "id": " jwt-users ",
                    "kind": " jwt_auth ",
                    "config": {
                        "algorithm": "HS256",
                        "secret_key": "valid-secret-key-for-test",
                        "token_sources": [{ "type": "header", "name": "authorization", "prefix": "Bearer " }],
                        "validate_exp": true,
                        "clock_skew_secs": 60,
                        "issuer": "auth.example.com",
                        "claims_to_headers": {},
                        "assert_claims": {},
                        "cache_ttl_secs": 300
                    }
                }
            ]
        }"#;

        let mut plugins = parse_plugins(json.as_bytes()).unwrap();
        assert_eq!(plugins.len(), 1);
        validate_plugins(&mut plugins).unwrap();
        assert_eq!(plugins[0].id, "jwt-users");
        assert_eq!(plugins[0].kind, "jwt_auth");

        let legacy_json =
            r#"{ "schema_version": 1, "plugins": [{ "id": "canary", "config": {} }] }"#;
        assert!(parse_plugins(legacy_json.as_bytes()).is_err());

        let multi_canary = r#"{
            "schema_version": 1,
            "plugins": [
                {
                    "id": "canary-orders",
                    "kind": "canary",
                    "config": { "canary_upstream": "orders-v2", "ratio": 100, "hash_headers": ["x-user-id"] }
                },
                {
                    "id": "canary-payments",
                    "kind": "canary",
                    "config": { "canary_upstream": "payments-v2", "ratio": 500, "hash_headers": ["x-tenant-id"] }
                }
            ]
        }"#;
        let mut canaries = parse_plugins(multi_canary.as_bytes()).unwrap();
        validate_plugins(&mut canaries).unwrap();
    }

    #[test]
    fn reject_unknown_kind() {
        let mut plugins = vec![PluginConfig {
            id: "unknown_custom_plugin".into(),
            kind: "unknown_custom_plugin".into(),
            config: serde_json::json!({}),
        }];

        assert!(matches!(
            validate_plugins(&mut plugins),
            Err(SyncError::Validation { .. })
        ));
    }

    #[test]
    fn binary_roundtrip() {
        let plugins = vec![PluginConfig {
            id: "jwt_auth".into(),
            kind: "jwt_auth".into(),
            config: serde_json::json!({ "issuer": "auth.example.com", "secret_key": "valid-secret-key-for-test", "max_age": 3600 }),
        }];

        let binary = compile_plugins_to_binary(&plugins, 15, [0x44u8; 32]).unwrap();
        let (header, restored) = unpack_plugins_from_binary(&binary).unwrap();
        assert_eq!(header.revision, 15);
        assert_eq!(restored, plugins);
    }

    #[test]
    fn metrics_exporter() {
        let json = r#"{
            "schema_version": 1,
            "plugins": [{
                "id": "prom-main",
                "kind": "metrics_exporter",
                "config": {
                    "targets": [{
                        "mode": "pull",
                        "listen": "0.0.0.0:9090",
                        "path": "/metrics",
                        "protocol": "http",
                        "scrape": { "timeout_ms": 5000, "max_concurrency": 16, "max_buffer_size_kb": 256 },
                        "tls": { "mode": "none" },
                        "cors": { "enabled": false, "allow_origins": [], "allow_methods": [], "allow_headers": [] },
                        "auth": { "mode": "none" }
                    }]
                }
            }]
        }"#;

        let mut plugins = parse_plugins(json.as_bytes()).unwrap();
        validate_plugins(&mut plugins).unwrap();
    }

    #[test]
    fn request_termination() {
        let term = |config: serde_json::Value| {
            vec![PluginConfig {
                id: "request_termination".into(),
                kind: "request_termination".into(),
                config,
            }]
        };

        assert!(
            validate_plugins(&mut term(serde_json::json!({
                "status_code": 503,
                "body": "Service Unavailable",
                "content_type": "text/plain",
                "headers": {}
            })))
            .is_ok()
        );

        for bad in [
            serde_json::json!({ "status_code": 199, "body": "Bad", "content_type": "text/plain", "headers": {} }),
            serde_json::json!({ "status_code": 600, "body": "Bad", "content_type": "text/plain", "headers": {} }),
            serde_json::json!({ "status_code": 503, "body": "down", "content_type": "text/plain", "headers": {}, "bypass_headers": [] }),
            serde_json::json!({ "status_code": 204, "body": "not allowed", "content_type": "text/plain", "headers": {} }),
            serde_json::json!({ "status_code": 503, "body": "", "content_type": "", "headers": { "transfer-encoding": "chunked" } }),
        ] {
            assert!(validate_plugins(&mut term(bad)).is_err());
        }
    }

    #[test]
    fn url_rewrite() {
        let mut valid = vec![PluginConfig {
            id: "url_rewrite".into(),
            kind: "url_rewrite".into(),
            config: serde_json::json!({
                "path_rules": [{ "find": "/api/v1/", "replace": "/" }],
                "query_mode": "keep",
                "query_replace": null,
                "remove_params": ["utm_source"],
                "query_append": "edge=velda"
            }),
        }];
        assert!(validate_plugins(&mut valid).is_ok());

        let mut legacy_unknown = vec![PluginConfig {
            id: "url_rewrite".into(),
            kind: "url_rewrite".into(),
            config: serde_json::json!({
                "path_rules": [],
                "query_mode": "drop",
                "query_replace": null,
                "remove_params": [],
                "query_append": null,
                "sanitize_path": true
            }),
        }];
        assert!(validate_plugins(&mut legacy_unknown).is_err());
    }

    #[test]
    fn validate_with_etps() {
        let etps = vec![
            crate::domain::etp::EtpSyncConfig {
                id: "redis-main".into(),
                kind: "redis".into(),
                security: velda_etp::EtpTransportSecurity::Plain,
                pool: velda_etp::EtpPoolSettings::default(),
                tls: None,
                settings: serde_json::json!({ "host": "127.0.0.1", "port": 6379 }),
                connection_key: String::new(),
                connection_secret: String::new(),
                edge_wrapped_secret: String::new(),
                sealed_payload: String::new(),
            },
            crate::domain::etp::EtpSyncConfig {
                id: "kc-main".into(),
                kind: "keycloak".into(),
                security: velda_etp::EtpTransportSecurity::Tls,
                pool: velda_etp::EtpPoolSettings::default(),
                tls: None,
                settings: serde_json::json!({ "host": "kc.local", "port": 8443 }),
                connection_key: String::new(),
                connection_secret: String::new(),
                edge_wrapped_secret: String::new(),
                sealed_payload: String::new(),
            },
        ];

        let oauth2_cfg = |etp_id: &str| PluginConfig {
            id: "oauth2_introspection".into(),
            kind: "oauth2_introspection".into(),
            config: serde_json::json!({
                "etp_id": etp_id,
                "client_id": "gw",
                "client_secret": "sec",
                "auth_method": "client_secret_basic",
                "token_headers": ["authorization"],
                "token_cookies": [],
                "token_query_params": [],
                "token_type_hint": "access_token",
                "cache_ttl_seconds": 60,
                "negative_cache_ttl_seconds": 10,
                "request_timeout_ms": 500,
                "required_scopes": [],
                "claims_to_headers": [],
                "hide_credentials": true,
                "fallback_behavior": "reject"
            }),
        };

        assert!(validate_plugins_with_etps(&mut [oauth2_cfg("kc-main")], &etps).is_ok());

        let err = validate_plugins_with_etps(&mut [oauth2_cfg("redis-main")], &etps).unwrap_err();
        assert!(err.to_string().contains("has kind 'redis'"));
    }
}
