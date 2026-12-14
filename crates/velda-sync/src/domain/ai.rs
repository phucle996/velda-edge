use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use super::{DomainHeader, compile_vlda_artifact, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;
use crate::domain::etp::EtpSyncConfig;
use crate::domain::listener::ListenerConfig;

pub const CURRENT_COMPILER_VERSION: u32 = 1;
const TAG_AI: [u8; 8] = *b"AIGATEWY";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmEndpointSyncConfig {
    pub address: String,
    #[serde(default = "default_weight")]
    pub weight: u32,
}

const fn default_weight() -> u32 {
    1
}

const fn default_ttft_timeout_ms() -> u64 {
    30_000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmUpstreamSyncConfig {
    pub id: String,
    #[serde(default = "default_transport")]
    pub transport: String,
    #[serde(default)]
    pub tls_enabled: bool,
    #[serde(default)]
    pub tls_sni: Option<String>,
    #[serde(default)]
    pub tls_insecure_skip_verify: bool,
    #[serde(default)]
    pub base_path: String,
    pub endpoints: Vec<LlmEndpointSyncConfig>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub kv_cache_affinity: bool,
    #[serde(default)]
    pub max_inflight_per_endpoint: u32,
    #[serde(default = "default_ttft_timeout_ms")]
    pub ttft_timeout_ms: u64,
    #[serde(default)]
    pub provider_api_key_sealed: Option<String>,
}

fn default_transport() -> String {
    "http1".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiKeySyncConfig {
    pub id: String,
    pub key_hash_hex: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub expires_at_unix: u64,
    #[serde(default)]
    pub allow_all_models: bool,
    #[serde(default)]
    pub allowed_models: Vec<String>,
    #[serde(default)]
    pub tokens_5h_limit: u64,
    #[serde(default)]
    pub tokens_7d_limit: u64,
    #[serde(default)]
    pub max_inflight: u32,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiGatewaySyncConfig {
    #[serde(default)]
    pub llm_upstreams: Vec<LlmUpstreamSyncConfig>,
    #[serde(default)]
    pub ai_keys: Vec<AiKeySyncConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiGatewaySyncFile {
    pub schema_version: u32,
    #[serde(default)]
    pub llm_upstreams: Vec<LlmUpstreamSyncConfig>,
    #[serde(default)]
    pub ai_keys: Vec<AiKeySyncConfig>,
}

pub fn parse_ai(payload: &[u8]) -> Result<AiGatewaySyncConfig, SyncError> {
    let file: AiGatewaySyncFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "ai".into(),
            reason: e.to_string(),
        })?;
    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "ai".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }
    Ok(AiGatewaySyncConfig {
        llm_upstreams: file.llm_upstreams,
        ai_keys: file.ai_keys,
    })
}

pub fn validate_ai(cfg: &mut AiGatewaySyncConfig) -> Result<(), SyncError> {
    let mut seen_upstreams = HashSet::with_capacity(cfg.llm_upstreams.len());
    for u in &mut cfg.llm_upstreams {
        trim_in_place(&mut u.id);
        trim_in_place(&mut u.transport);
        trim_in_place(&mut u.base_path);
        if u.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: "LLM upstream has empty 'id'".into(),
            });
        }
        if !seen_upstreams.insert(u.id.clone()) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("Duplicate LLM upstream ID '{}'", u.id),
            });
        }
        if !matches!(u.transport.as_str(), "http1" | "http2" | "rdma") {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "LLM upstream '{}' has unsupported transport '{}' (expected http1, http2, or rdma)",
                    u.id, u.transport
                ),
            });
        }
        if u.endpoints.is_empty() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("LLM upstream '{}' must declare at least one endpoint", u.id),
            });
        }
        for ep in &mut u.endpoints {
            trim_in_place(&mut ep.address);
            if ep.address.parse::<SocketAddr>().is_err() && !ep.address.contains(':') {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' has invalid endpoint address '{}'",
                        u.id, ep.address
                    ),
                });
            }
        }
        for m in &mut u.models {
            trim_in_place(m);
            if m.is_empty() {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!("LLM upstream '{}' contains an empty model name", u.id),
                });
            }
        }
        if u.ttft_timeout_ms == 0 {
            u.ttft_timeout_ms = default_ttft_timeout_ms();
        }
    }

    let mut seen_keys = HashSet::with_capacity(cfg.ai_keys.len());
    let mut seen_hashes = HashSet::with_capacity(cfg.ai_keys.len());
    for k in &mut cfg.ai_keys {
        trim_in_place(&mut k.id);
        trim_in_place(&mut k.key_hash_hex);
        if k.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: "AI key has empty 'id'".into(),
            });
        }
        if !seen_keys.insert(k.id.clone()) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("Duplicate AI key ID '{}'", k.id),
            });
        }
        if decode_hex_32(&k.key_hash_hex).is_none() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "AI key '{}' has invalid key_hash_hex (must be 64 hex chars)",
                    k.id
                ),
            });
        }
        if !seen_hashes.insert(k.key_hash_hex.to_ascii_lowercase()) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("Duplicate AI key hash detected for '{}'", k.id),
            });
        }
        for m in &mut k.allowed_models {
            trim_in_place(m);
        }
        k.allowed_models.retain(|m| !m.is_empty());
    }
    Ok(())
}

pub fn validate_ai_listeners(
    listeners: &[ListenerConfig],
    etps: &[EtpSyncConfig],
    ai: &AiGatewaySyncConfig,
) -> Result<(), SyncError> {
    let etp_kinds: HashMap<&str, &str> = etps
        .iter()
        .map(|e| (e.id.as_str(), e.kind.as_str()))
        .collect();
    let upstreams: HashMap<&str, &LlmUpstreamSyncConfig> = ai
        .llm_upstreams
        .iter()
        .map(|u| (u.id.as_str(), u))
        .collect();

    for l in listeners {
        if l.application.protocol != "ai" {
            continue;
        }
        let Some(ref ai_cfg) = l.ai else {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "AI listener '{}' requires an 'ai' configuration block",
                    l.id
                ),
            });
        };
        let Some(&kind) = etp_kinds.get(ai_cfg.quota_etp_id.as_str()) else {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "AI listener '{}' references unknown quota_etp_id '{}'",
                    l.id, ai_cfg.quota_etp_id
                ),
            });
        };
        if !velda_ai::is_allowed_quota_etp_kind_str(kind) {
            return Err(SyncError::Validation {
                domain: "listeners".into(),
                reason: format!(
                    "AI listener '{}' quota_etp_id '{}' has unsupported kind '{}' (must be KV or SQL storage ETP)",
                    l.id, ai_cfg.quota_etp_id, kind
                ),
            });
        }
        for mapping in &ai_cfg.model_mappings {
            let Some(u) = upstreams.get(mapping.llm_upstream_id.as_str()) else {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' maps model '{}' to unknown llm_upstream_id '{}'",
                        l.id, mapping.model, mapping.llm_upstream_id
                    ),
                });
            };
            if !u.models.is_empty() && !u.models.iter().any(|m| m == &mapping.model) {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' maps model '{}' to llm_upstream '{}', which does not declare that model",
                        l.id, mapping.model, mapping.llm_upstream_id
                    ),
                });
            }
        }
        if let Some(ref cache) = ai_cfg.cache
            && cache.enabled
            && cache.semantic_enabled
        {
            let emb_uid = cache.embedding_upstream_id.as_deref().unwrap_or("");
            if !upstreams.contains_key(emb_uid) {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' semantic cache references unknown embedding_upstream_id '{}'",
                        l.id, emb_uid
                    ),
                });
            }
            if let Some(ref vetp) = cache.vector_etp_id {
                let Some(&vkind) = etp_kinds.get(vetp.as_str()) else {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "AI listener '{}' semantic cache references unknown vector_etp_id '{}'",
                            l.id, vetp
                        ),
                    });
                };
                if !velda_ai::is_allowed_quota_etp_kind_str(vkind) {
                    return Err(SyncError::Validation {
                        domain: "listeners".into(),
                        reason: format!(
                            "AI listener '{}' semantic cache vector_etp_id '{}' has unsupported kind '{}'",
                            l.id, vetp, vkind
                        ),
                    });
                }
            }
        }
    }
    Ok(())
}

pub fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let b = hex.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(b[i * 2])?;
        let lo = hex_nibble(b[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

#[inline]
fn hex_nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

pub fn compile_ai_to_binary(
    cfg: &AiGatewaySyncConfig,
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    compile_vlda_artifact(
        "ai",
        TAG_AI,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        cfg.llm_upstreams.len().saturating_mul(256) + cfg.ai_keys.len().saturating_mul(128),
        cfg,
    )
}

pub fn unpack_ai_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, AiGatewaySyncConfig), SyncError> {
    unpack_vlda_artifact("ai", TAG_AI, Some(CURRENT_COMPILER_VERSION), bytes)
}
