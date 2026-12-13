use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use velda_etp::config::json_value_bincode;
use velda_etp::{EtpEntryConfig, EtpKind, EtpPoolSettings, EtpTlsConfig, EtpTransportSecurity};
use velda_plugin::PluginConfig;

use crate::SyncError;

const DOMAIN_MAGIC: [u8; 4] = *b"VETP";
const CURRENT_FORMAT_VERSION: u32 = 3;
const CURRENT_COMPILER_VERSION: u32 = 3;
const TAG_ETP: [u8; 8] = *b"ETP\0\0\0\0\0";

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainHeader {
    pub magic: [u8; 4],
    pub format_version: u32,
    pub compiler_version: u32,
    pub schema_version: u32,
    pub domain_tag: [u8; 8],
    pub revision: u64,
    pub payload_size: u64,
    pub payload_checksum: [u8; 32],
}

const DOMAIN_HEADER_SIZE: usize = std::mem::size_of::<DomainHeader>();

fn default_settings() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtpSyncConfig {
    pub id: String,
    pub kind: String,
    pub security: EtpTransportSecurity,
    #[serde(default)]
    pub pool: EtpPoolSettings,
    #[serde(default)]
    pub tls: Option<EtpTlsConfig>,
    #[serde(default = "default_settings", with = "json_value_bincode")]
    pub settings: serde_json::Value,
    #[serde(default)]
    pub connection_key: String,
    #[serde(default)]
    pub connection_secret: String,
    #[serde(default)]
    pub edge_wrapped_secret: String,
    #[serde(default)]
    pub sealed_payload: String,
}

fn validate_vseal_json(val: &serde_json::Value, has_sealed: &mut bool) -> Result<(), SyncError> {
    match val {
        serde_json::Value::String(s) => {
            if velda_seal::is_sealed(s) {
                *has_sealed = true;
                velda_seal::validate_envelope_format(s).map_err(|e| SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("Invalid vseal:v1 envelope in ETP settings: {e}"),
                })?;
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                validate_vseal_json(item, has_sealed)?;
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values() {
                validate_vseal_json(v, has_sealed)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl EtpSyncConfig {
    #[inline]
    pub fn is_sealed(&self) -> bool {
        !self.sealed_payload.is_empty()
    }

    pub fn to_entry_config(&self) -> Result<EtpEntryConfig, SyncError> {
        let trimmed_id = self.id.trim().to_string();
        let kind = EtpKind::from_str(&self.kind).ok_or_else(|| SyncError::Validation {
            domain: "etp".into(),
            reason: format!("ETP '{}' has unsupported kind '{}'", self.id, self.kind),
        })?;
        Ok(EtpEntryConfig {
            id: trimmed_id,
            kind,
            security: self.security,
            pool: self.pool.clone(),
            tls: self.tls.clone(),
            settings: self.settings.clone(),
        })
    }

    pub fn to_entry_config_unsealed_with_keyring(
        &self,
        keyring: &velda_seal::SealKeyring,
        edge_seal_key: Option<&str>,
    ) -> Result<EtpEntryConfig, SyncError> {
        if self.is_sealed() {
            return self.to_entry_config_unsealed(edge_seal_key);
        }
        let mut entry = self.to_entry_config()?;
        let aad = velda_seal::aad_etp(&entry.id);
        keyring
            .unseal_json_in_place(&mut entry.settings, aad.as_bytes())
            .map_err(|e| SyncError::Validation {
                domain: "etp".into(),
                reason: format!("Failed to unseal ETP '{}' settings: {e}", entry.id),
            })?;
        if let Some(ref mut tls) = entry.tls
            && let Some(ref mut key_pem) = tls.client_key_pem
            && velda_seal::is_sealed(key_pem)
        {
            *key_pem = keyring
                .unseal_string(key_pem, aad.as_bytes())
                .map_err(|e| SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("Failed to unseal ETP '{}' client_key_pem: {e}", entry.id),
                })?;
        }
        entry.validate().map_err(|e| SyncError::Validation {
            domain: "etp".into(),
            reason: e.to_string(),
        })?;
        Ok(entry)
    }

    pub fn unseal_connection_secret(
        &self,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Option<String>, SyncError> {
        let trimmed = self.connection_secret.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let aad = velda_seal::aad_etp(self.id.trim());
        keyring
            .unseal_string(trimmed, aad.as_bytes())
            .map(Some)
            .map_err(|e| SyncError::Validation {
                domain: "etp".into(),
                reason: format!("Failed to unseal ETP '{}' connection_secret: {e}", self.id),
            })
    }

    pub fn to_entry_config_unsealed(
        &self,
        edge_seal_key: Option<&str>,
    ) -> Result<EtpEntryConfig, SyncError> {
        if !self.is_sealed() {
            return self.to_entry_config();
        }
        let trimmed_id = self.id.trim().to_string();
        let kind = EtpKind::from_str(&self.kind).ok_or_else(|| SyncError::Validation {
            domain: "etp".into(),
            reason: format!("ETP '{}' has unsupported kind '{}'", self.id, self.kind),
        })?;
        let mut conn_secret = velda_etp::unwrap_etp_secret(
            edge_seal_key,
            &trimmed_id,
            &self.connection_key,
            &self.edge_wrapped_secret,
        )
        .map_err(|e| SyncError::Validation {
            domain: "etp".into(),
            reason: e.to_string(),
        })?;
        let payload_res = velda_etp::unseal_etp_blob(
            &trimmed_id,
            &self.connection_key,
            &conn_secret,
            &self.sealed_payload,
        );
        velda_etp::wipe_bytes(&mut conn_secret);
        let payload = payload_res.map_err(|e| SyncError::Validation {
            domain: "etp".into(),
            reason: e.to_string(),
        })?;
        let entry = EtpEntryConfig {
            id: trimmed_id,
            kind,
            security: self.security,
            pool: payload.pool,
            tls: payload.tls,
            settings: payload.settings,
        };
        entry.validate().map_err(|e| SyncError::Validation {
            domain: "etp".into(),
            reason: e.to_string(),
        })?;
        Ok(entry)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtpFile {
    pub schema_version: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub etps: Vec<EtpSyncConfig>,
}

pub fn parse_etps(raw_json: &[u8]) -> Result<EtpFile, SyncError> {
    let file: EtpFile = serde_json::from_slice(raw_json).map_err(|e| SyncError::InvalidJson {
        domain: "etp".into(),
        reason: e.to_string(),
    })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "etp".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file)
}

pub fn validate_etps(file: &EtpFile) -> Result<(), SyncError> {
    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "etp".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    if file.etps.len() > velda_core::MAX_ETP_TARGETS {
        return Err(SyncError::Validation {
            domain: "etp".into(),
            reason: format!(
                "ETP count {} exceeds maximum {}",
                file.etps.len(),
                velda_core::MAX_ETP_TARGETS
            ),
        });
    }

    let mut seen_ids = HashSet::with_capacity(file.etps.len());

    for entry in &file.etps {
        let id = entry.id.trim();
        if id.is_empty() {
            return Err(SyncError::Validation {
                domain: "etp".into(),
                reason: "ETP entry 'id' cannot be empty".into(),
            });
        }
        if !seen_ids.insert(id) {
            return Err(SyncError::Validation {
                domain: "etp".into(),
                reason: format!("Duplicate ETP id '{id}'"),
            });
        }

        if entry.is_sealed() {
            if EtpKind::from_str(&entry.kind).is_none() {
                return Err(SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("ETP '{id}' has unsupported kind '{}'", entry.kind),
                });
            }
            if entry.connection_key.trim().is_empty() {
                return Err(SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("Sealed ETP '{id}' is missing connection_key"),
                });
            }
            if !entry
                .edge_wrapped_secret
                .starts_with(velda_etp::EDGE_ENC_PREFIX)
            {
                return Err(SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("Sealed ETP '{id}' has invalid edge_wrapped_secret prefix"),
                });
            }
            if !entry.sealed_payload.starts_with(velda_etp::ETP_ENC_PREFIX) {
                return Err(SyncError::Validation {
                    domain: "etp".into(),
                    reason: format!("Sealed ETP '{id}' has invalid sealed_payload prefix"),
                });
            }
        } else {
            let mut has_vseal = false;
            validate_vseal_json(&entry.settings, &mut has_vseal)?;
            if !entry.connection_secret.is_empty()
                && velda_seal::is_sealed(&entry.connection_secret)
            {
                velda_seal::validate_envelope_format(&entry.connection_secret).map_err(|e| {
                    SyncError::Validation {
                        domain: "etp".into(),
                        reason: format!("ETP '{id}' has invalid sealed connection_secret: {e}"),
                    }
                })?;
            }
            if let Some(ref tls) = entry.tls
                && let Some(ref key_pem) = tls.client_key_pem
                && velda_seal::is_sealed(key_pem)
            {
                has_vseal = true;
                velda_seal::validate_envelope_format(key_pem).map_err(|e| {
                    SyncError::Validation {
                        domain: "etp".into(),
                        reason: format!("ETP '{id}' has invalid sealed client_key_pem: {e}"),
                    }
                })?;
            }
            let runtime_entry = entry.to_entry_config()?;
            runtime_entry
                .validate()
                .map_err(|e| SyncError::Validation {
                    domain: "etp".into(),
                    reason: e.to_string(),
                })?;
            if !has_vseal {
                let _ = velda_etp::registry::build_instance(&runtime_entry).map_err(|e| {
                    SyncError::Validation {
                        domain: "etp".into(),
                        reason: e.to_string(),
                    }
                })?;
            }
        }
    }

    Ok(())
}

fn allowed_etp_kinds_for_plugin(plugin_kind: &str) -> Option<&'static [EtpKind]> {
    match plugin_kind {
        "openai_token_quota" | "api_metering" => Some(&[
            EtpKind::Redis,
            EtpKind::Valkey,
            EtpKind::Dragonfly,
            EtpKind::AwsElastiCache,
            EtpKind::GcpMemorystore,
            EtpKind::Upstash,
            EtpKind::Postgres,
            EtpKind::MySql,
            EtpKind::DynamoDb,
        ]),
        "rate_limit" => Some(&[
            EtpKind::Redis,
            EtpKind::Valkey,
            EtpKind::Dragonfly,
            EtpKind::AwsElastiCache,
            EtpKind::GcpMemorystore,
            EtpKind::Upstash,
            EtpKind::Memcached,
            EtpKind::DynamoDb,
            EtpKind::Postgres,
            EtpKind::MySql,
            EtpKind::Nats,
            EtpKind::ClickHouse,
            EtpKind::Elasticsearch,
            EtpKind::S3,
        ]),
        "log_exporter" => Some(&[
            EtpKind::ClickHouse,
            EtpKind::Elasticsearch,
            EtpKind::Loki,
            EtpKind::S3,
            EtpKind::Kafka,
            EtpKind::Otlp,
        ]),
        "metrics_exporter" => Some(&[EtpKind::Otlp, EtpKind::Statsd]),
        "trace_exporter" => Some(&[EtpKind::Otlp]),
        "jwt_auth" => Some(&[
            EtpKind::Vault,
            EtpKind::AwsSecretsManager,
            EtpKind::S3,
            EtpKind::Keycloak,
            EtpKind::Hydra,
            EtpKind::Authelia,
            EtpKind::Okta,
            EtpKind::Auth0,
            EtpKind::EntraId,
            EtpKind::Cognito,
            EtpKind::Oidc,
        ]),
        "oauth2_introspection" => Some(&[
            EtpKind::Vault,
            EtpKind::Keycloak,
            EtpKind::Hydra,
            EtpKind::Authelia,
            EtpKind::Okta,
            EtpKind::Auth0,
            EtpKind::EntraId,
            EtpKind::Cognito,
            EtpKind::Oidc,
        ]),
        "api_key_auth" => Some(&[
            EtpKind::Redis,
            EtpKind::Valkey,
            EtpKind::Dragonfly,
            EtpKind::AwsElastiCache,
            EtpKind::GcpMemorystore,
            EtpKind::Upstash,
            EtpKind::DynamoDb,
            EtpKind::Postgres,
            EtpKind::MySql,
            EtpKind::Vault,
            EtpKind::AwsSecretsManager,
            EtpKind::S3,
        ]),
        "serverless_invoke" => Some(&[
            EtpKind::AwsLambda,
            EtpKind::GcpCloudFunctions,
            EtpKind::GcpCloudRun,
            EtpKind::AzureFunctions,
            EtpKind::CloudflareWorkers,
            EtpKind::VercelFunctions,
            EtpKind::SupabaseEdge,
            EtpKind::DenoDeploy,
            EtpKind::FastlyCompute,
            EtpKind::NetlifyFunctions,
            EtpKind::OpenWhisk,
            EtpKind::OpenFaaS,
            EtpKind::Knative,
            EtpKind::AlibabaFc,
            EtpKind::TencentScf,
            EtpKind::HttpFaas,
        ]),
        _ => None,
    }
}

fn validate_etp_ref_object(
    plugin_id: &str,
    plugin_kind: &str,
    obj: &serde_json::Map<String, serde_json::Value>,
    etp_kinds: &HashMap<&str, EtpKind>,
) -> Result<(), SyncError> {
    if let Some(mode) = obj.get("mode").and_then(|v| v.as_str())
        && (mode == "local" || mode == "pull")
    {
        if obj.get("etp_id").is_some_and(|v| !v.is_null()) {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' target with mode '{mode}' must not reference 'etp_id'"
                ),
            });
        }
        return Ok(());
    }
    let Some(etp_id_val) = obj.get("etp_id").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let etp_id = etp_id_val
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SyncError::Validation {
            domain: "plugins".into(),
            reason: format!("Plugin '{plugin_id}' has empty or non-string 'etp_id'"),
        })?;

    let actual_kind = etp_kinds
        .get(etp_id)
        .copied()
        .ok_or_else(|| SyncError::Validation {
            domain: "plugins".into(),
            reason: format!("Plugin '{plugin_id}' references unknown etp_id '{etp_id}'"),
        })?;

    if let Some(declared_kind_val) = obj.get("etp_kind").filter(|v| !v.is_null()) {
        let declared_raw = declared_kind_val
            .as_str()
            .ok_or_else(|| SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' has non-string 'etp_kind' for etp_id '{etp_id}'"
                ),
            })?;
        let declared_kind =
            EtpKind::from_str(declared_raw).ok_or_else(|| SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' specifies unsupported etp_kind '{declared_raw}'"
                ),
            })?;
        if actual_kind != declared_kind {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' expects etp_id '{etp_id}' to have kind '{}', got '{}'",
                    declared_kind.as_str(),
                    actual_kind.as_str()
                ),
            });
        }
    }

    match allowed_etp_kinds_for_plugin(plugin_kind) {
        Some(allowed_kinds) if !allowed_kinds.contains(&actual_kind) => {
            let expected_list: Vec<&str> = allowed_kinds.iter().map(EtpKind::as_str).collect();
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' (kind '{plugin_kind}') requires ETP kind in [{}], but etp_id '{etp_id}' has kind '{}'",
                    expected_list.join(", "),
                    actual_kind.as_str()
                ),
            });
        }
        None => {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' (kind '{plugin_kind}') does not support 'etp_id' references (referenced '{etp_id}' of kind '{}')",
                    actual_kind.as_str()
                ),
            });
        }
        Some(_) => {}
    }

    if plugin_kind == "log_exporter" && actual_kind == EtpKind::Kafka {
        let has_topic = obj
            .get("topic")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if !has_topic {
            return Err(SyncError::Validation {
                domain: "plugins".into(),
                reason: format!(
                    "Plugin '{plugin_id}' Kafka log_exporter target '{etp_id}' requires non-empty 'topic'"
                ),
            });
        }
    }

    Ok(())
}

pub fn validate_plugin_etp_references(
    plugins: &[PluginConfig],
    etps: &[EtpSyncConfig],
) -> Result<(), SyncError> {
    let mut etp_kinds: HashMap<&str, EtpKind> = HashMap::with_capacity(etps.len());
    for etp in etps {
        let kind = EtpKind::from_str(&etp.kind).ok_or_else(|| SyncError::Validation {
            domain: "etp".into(),
            reason: format!("ETP '{}' has unsupported kind '{}'", etp.id, etp.kind),
        })?;
        etp_kinds.insert(etp.id.trim(), kind);
    }

    for plugin in plugins {
        let Some(obj) = plugin.config.as_object() else {
            continue;
        };
        validate_etp_ref_object(&plugin.id, &plugin.kind, obj, &etp_kinds)?;

        let Some(targets) = obj.get("targets").and_then(|v| v.as_array()) else {
            continue;
        };
        for target in targets {
            if let Some(target_obj) = target.as_object() {
                validate_etp_ref_object(&plugin.id, &plugin.kind, target_obj, &etp_kinds)?;
            }
        }
    }

    Ok(())
}

pub fn compile_etps(file: &EtpFile) -> Result<Vec<u8>, SyncError> {
    validate_etps(file)?;

    let mut binary_output = vec![0u8; DOMAIN_HEADER_SIZE];
    bincode::serialize_into(&mut binary_output, file).map_err(|e| SyncError::Compile {
        domain: "etp".into(),
        reason: e.to_string(),
    })?;

    let payload_len = binary_output.len() - DOMAIN_HEADER_SIZE;
    let mut hasher = Sha256::new();
    hasher.update(&binary_output[DOMAIN_HEADER_SIZE..]);
    let payload_checksum: [u8; 32] = hasher.finalize().into();

    let header = DomainHeader {
        magic: DOMAIN_MAGIC,
        format_version: CURRENT_FORMAT_VERSION,
        compiler_version: CURRENT_COMPILER_VERSION,
        schema_version: file.schema_version,
        domain_tag: TAG_ETP,
        revision: file.revision,
        payload_size: payload_len as u64,
        payload_checksum,
    };

    let header_bytes = bincode::serialize(&header).map_err(|e| SyncError::Compile {
        domain: "etp".into(),
        reason: e.to_string(),
    })?;
    binary_output[..DOMAIN_HEADER_SIZE].copy_from_slice(&header_bytes);

    Ok(binary_output)
}

pub fn unpack_etps(bytes: &[u8]) -> Result<EtpFile, SyncError> {
    if bytes.len() < DOMAIN_HEADER_SIZE {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: "Artifact smaller than header size".into(),
        });
    }

    let header: DomainHeader =
        bincode::deserialize(&bytes[..DOMAIN_HEADER_SIZE]).map_err(|e| SyncError::Compile {
            domain: "etp".into(),
            reason: format!("Corrupted header: {e}"),
        })?;

    if header.magic != DOMAIN_MAGIC {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: "Invalid ETP magic bytes".into(),
        });
    }
    if header.format_version != CURRENT_FORMAT_VERSION {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: format!("Unsupported ETP format version {}", header.format_version),
        });
    }
    if header.domain_tag != TAG_ETP {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: "Domain tag mismatch".into(),
        });
    }

    let payload_bytes = &bytes[DOMAIN_HEADER_SIZE..];
    if payload_bytes.len() as u64 != header.payload_size {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: "Payload size mismatch".into(),
        });
    }

    let mut hasher = Sha256::new();
    hasher.update(payload_bytes);
    let actual_hash: [u8; 32] = hasher.finalize().into();
    if actual_hash != header.payload_checksum {
        return Err(SyncError::Compile {
            domain: "etp".into(),
            reason: "Payload checksum mismatch".into(),
        });
    }

    let file: EtpFile = bincode::deserialize(payload_bytes).map_err(|e| SyncError::Compile {
        domain: "etp".into(),
        reason: format!("Failed to deserialize payload: {e}"),
    })?;

    validate_etps(&file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::generate_simple_self_signed;

    fn etp(
        id: &str,
        kind: &str,
        security: EtpTransportSecurity,
        settings: serde_json::Value,
    ) -> EtpSyncConfig {
        EtpSyncConfig {
            id: id.into(),
            kind: kind.into(),
            security,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings,
            connection_key: String::new(),
            connection_secret: String::new(),
            edge_wrapped_secret: String::new(),
            sealed_payload: String::new(),
        }
    }

    fn plugin(id: &str, kind: &str, config: serde_json::Value) -> PluginConfig {
        PluginConfig {
            id: id.into(),
            kind: kind.into(),
            config,
        }
    }

    fn sample_json() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 7,
            "etps": [
                {
                    "id": "redis-main",
                    "kind": "redis",
                    "security": "plain",
                    "pool": {
                        "prewarm": 2,
                        "connect_timeout_ms": 2000,
                        "idle_timeout_ms": 30000
                    },
                    "settings": { "host": "127.0.0.1", "port": 6379 }
                },
                {
                    "id": "loki-primary",
                    "kind": "loki",
                    "security": "tls",
                    "settings": { "host": "loki.example.com", "port": 3100, "base_path": "/loki/api/v1/push" }
                }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn etp_roundtrip() {
        let raw = sample_json();
        let file = parse_etps(&raw).unwrap();
        assert_eq!(file.revision, 7);
        assert_eq!(file.etps.len(), 2);

        validate_etps(&file).unwrap();
        let bin = compile_etps(&file).unwrap();
        assert_eq!(&bin[..4], &DOMAIN_MAGIC);
        assert_eq!(unpack_etps(&bin).unwrap(), file);
    }

    #[test]
    fn validate_etp_errors() {
        let dup_json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 1,
            "etps": [
                { "id": "dup", "kind": "redis", "security": "plain", "settings": { "host": "127.0.0.1", "port": 6379 } },
                { "id": "dup", "kind": "loki", "security": "plain", "settings": { "host": "127.0.0.1", "port": 3100 } }
            ]
        }))
        .unwrap();
        assert!(validate_etps(&parse_etps(&dup_json).unwrap()).is_err());

        let bad_pem_json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 1,
            "etps": [{
                "id": "tls-bad",
                "kind": "loki",
                "security": "tls",
                "tls": { "ca_cert_pem": "NOT A PEM" },
                "settings": { "host": "127.0.0.1", "port": 3100 }
            }]
        }))
        .unwrap();
        assert!(validate_etps(&parse_etps(&bad_pem_json).unwrap()).is_err());

        let cert = generate_simple_self_signed(vec!["loki.local".into()]).unwrap();
        let good_pem_json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 1,
            "etps": [{
                "id": "tls-ok",
                "kind": "loki",
                "security": "tls",
                "tls": { "ca_cert_pem": cert.cert.pem() },
                "settings": { "host": "127.0.0.1", "port": 3100 }
            }]
        }))
        .unwrap();
        validate_etps(&parse_etps(&good_pem_json).unwrap()).unwrap();

        let url_etp_json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 1,
            "etps": [{
                "id": "url-rejected",
                "kind": "loki",
                "security": "plain",
                "settings": { "endpoint": "http://127.0.0.1:3100" }
            }]
        }))
        .unwrap();
        assert!(validate_etps(&parse_etps(&url_etp_json).unwrap()).is_err());

        let plain_tls_json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "revision": 1,
            "etps": [{
                "id": "plain-tls-rejected",
                "kind": "loki",
                "security": "plain",
                "tls": { "ca_cert_pem": cert.cert.pem() },
                "settings": { "host": "127.0.0.1", "port": 3100 }
            }]
        }))
        .unwrap();
        assert!(validate_etps(&parse_etps(&plain_tls_json).unwrap()).is_err());
    }

    #[test]
    fn plugin_etp_references() {
        let etp_file = parse_etps(&sample_json()).unwrap();

        validate_plugin_etp_references(
            &[plugin(
                "log_exporter",
                "log_exporter",
                serde_json::json!({ "targets": [{ "mode": "etp", "etp_id": "loki-primary" }] }),
            )],
            &etp_file.etps,
        )
        .unwrap();

        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "log_exporter",
                    "log_exporter",
                    serde_json::json!({ "targets": [{ "mode": "etp", "etp_id": "non-existent" }] }),
                )],
                &etp_file.etps,
            )
            .is_err()
        );
        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "log_exporter",
                    "log_exporter",
                    serde_json::json!({ "targets": [{ "mode": "etp", "etp_id": "redis-main" }] }),
                )],
                &etp_file.etps,
            )
            .is_err()
        );
        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "rate_limit",
                    "rate_limit",
                    serde_json::json!({ "etp_id": "redis-main", "etp_kind": "s3" }),
                )],
                &etp_file.etps,
            )
            .is_err()
        );

        let multi_etps = vec![
            etp(
                "vault-main",
                "vault",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1", "port": 8200, "token": "root" }),
            ),
            etp(
                "kc-main",
                "keycloak",
                EtpTransportSecurity::Tls,
                serde_json::json!({ "host": "kc.local", "port": 8443 }),
            ),
            etp_file.etps[0].clone(),
        ];

        for kind in ["jwt_auth", "oauth2_introspection"] {
            for id in ["vault-main", "kc-main"] {
                validate_plugin_etp_references(
                    &[plugin(kind, kind, serde_json::json!({ "etp_id": id }))],
                    &multi_etps,
                )
                .unwrap();
            }
            assert!(
                validate_plugin_etp_references(
                    &[plugin(
                        kind,
                        kind,
                        serde_json::json!({ "etp_id": "redis-main" })
                    )],
                    &multi_etps,
                )
                .is_err()
            );
        }

        validate_plugin_etp_references(
            &[plugin(
                "jwt_auth",
                "jwt_auth",
                serde_json::json!({ "mode": "internal", "etp_id": null }),
            )],
            &multi_etps,
        )
        .unwrap();

        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "cors",
                    "cors",
                    serde_json::json!({ "etp_id": "redis-main" })
                )],
                &multi_etps,
            )
            .is_err()
        );
    }

    #[test]
    fn storage_etp_kinds() {
        let etps = vec![
            etp(
                "sot-redis",
                "redis",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-mc",
                "memcached",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-ddb",
                "dynamodb",
                EtpTransportSecurity::Tls,
                serde_json::json!({ "region": "us-east-1" }),
            ),
            etp(
                "sot-pg",
                "postgres",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-mysql",
                "mysql",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-nats",
                "nats",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-ch",
                "clickhouse",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1", "port": 8123 }),
            ),
            etp(
                "sot-es",
                "elasticsearch",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1", "port": 9200 }),
            ),
            etp(
                "sot-s3",
                "s3",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1", "port": 9000, "bucket": "rl" }),
            ),
            etp(
                "sot-valkey",
                "valkey",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-dragonfly",
                "dragonfly",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-aws-ec",
                "aws_elasticache",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-gcp-ms",
                "gcp_memorystore",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "sot-upstash",
                "upstash",
                EtpTransportSecurity::Tls,
                serde_json::json!({ "host": "up.local", "token": "t" }),
            ),
            etp(
                "kv-vault",
                "vault",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "host": "127.0.0.1" }),
            ),
            etp(
                "delta-kafka",
                "kafka",
                EtpTransportSecurity::Plain,
                serde_json::json!({ "brokers": ["127.0.0.1:9092"] }),
            ),
        ];

        for id in [
            "sot-redis",
            "sot-mc",
            "sot-ddb",
            "sot-pg",
            "sot-mysql",
            "sot-nats",
            "sot-ch",
            "sot-es",
            "sot-s3",
            "sot-valkey",
            "sot-dragonfly",
            "sot-aws-ec",
            "sot-gcp-ms",
            "sot-upstash",
        ] {
            validate_plugin_etp_references(
                &[plugin(
                    "rate_limit",
                    "rate_limit",
                    serde_json::json!({ "etp_id": id }),
                )],
                &etps,
            )
            .unwrap();
        }
        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "rate_limit",
                    "rate_limit",
                    serde_json::json!({ "etp_id": "delta-kafka" })
                )],
                &etps,
            )
            .is_err()
        );

        for id in [
            "sot-redis",
            "sot-valkey",
            "sot-dragonfly",
            "sot-aws-ec",
            "sot-gcp-ms",
            "sot-upstash",
            "sot-pg",
            "sot-mysql",
            "sot-ddb",
        ] {
            for kind in ["api_metering", "openai_token_quota"] {
                validate_plugin_etp_references(
                    &[plugin(kind, kind, serde_json::json!({ "etp_id": id }))],
                    &etps,
                )
                .unwrap();
            }
        }
        for rejected in ["sot-mc", "sot-ch", "sot-s3", "delta-kafka"] {
            for kind in ["api_metering", "openai_token_quota"] {
                assert!(
                    validate_plugin_etp_references(
                        &[plugin(
                            kind,
                            kind,
                            serde_json::json!({ "etp_id": rejected })
                        )],
                        &etps,
                    )
                    .is_err()
                );
            }
        }

        for id in ["sot-redis", "kv-vault"] {
            validate_plugin_etp_references(
                &[plugin(
                    "api_key_auth",
                    "api_key_auth",
                    serde_json::json!({ "mode": "external", "etp_id": id }),
                )],
                &etps,
            )
            .unwrap();
        }
        assert!(
            validate_plugin_etp_references(
                &[plugin(
                    "api_key_auth",
                    "api_key_auth",
                    serde_json::json!({ "mode": "external", "etp_id": "delta-kafka" }),
                )],
                &etps,
            )
            .is_err()
        );
    }
}
