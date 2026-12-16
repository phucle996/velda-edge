use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use super::{DomainHeader, compile_vlda_artifact, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;
use crate::domain::etp::EtpSyncConfig;
use crate::domain::listener::ListenerConfig;

pub const CURRENT_COMPILER_VERSION: u32 = 8;
const TAG_AI: [u8; 8] = *b"AIGATEWY";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmEndpointSyncConfig {
    pub address: String,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmHeaderSyncConfig {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmUpstreamSyncConfig {
    pub id: String,
    pub transport: String,
    pub base_path: String,
    pub endpoints: Vec<LlmEndpointSyncConfig>,
    pub headers: Vec<LlmHeaderSyncConfig>,
    pub kv_cache_affinity: bool,
    pub max_inflight_per_endpoint: u32,
    pub ttft_timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiGuardrailConfig {
    pub enabled: bool,
    pub action: String,
    pub scan_output: bool,
    pub detect_secrets: bool,
    pub detect_pii: bool,
    pub detect_prompt_injection: bool,
    pub blocked_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiCacheConfig {
    pub enabled: bool,
    pub exact_max_bytes: usize,
    pub ttl_secs: u64,
    pub semantic_enabled: bool,
    pub embedding_model_id: Option<String>,
    pub vector_etp_id: Option<String>,
    pub similarity_threshold: Option<f32>,
    pub max_semantic_candidates: Option<usize>,
    pub charge_quota_on_hit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiModelSyncConfig {
    pub id: String,
    pub model_name: String,
    pub llm_upstream_id: String,
    pub guardrail: Option<AiGuardrailConfig>,
    pub cache: Option<AiCacheConfig>,
    pub tokens_5h_limit: u64,
    pub tokens_7d_limit: u64,
    pub max_inflight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiKeySyncConfig {
    pub key_hash_hex: String,
    pub expires_at_unix: u64,
    pub allowed_models: Vec<String>,
    pub tokens_5h_limit: u64,
    pub tokens_7d_limit: u64,
    pub max_inflight: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AiGatewaySyncConfig {
    pub ai_models: Vec<AiModelSyncConfig>,
    pub llm_upstreams: Vec<LlmUpstreamSyncConfig>,
    pub ai_keys: Vec<AiKeySyncConfig>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiGatewaySyncFile {
    pub schema_version: u32,
    pub ai_models: Vec<AiModelSyncConfig>,
    pub llm_upstreams: Vec<LlmUpstreamSyncConfig>,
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
        ai_models: file.ai_models,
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
            if ep.weight == 0 {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' endpoint '{}' requires weight >= 1",
                        u.id, ep.address
                    ),
                });
            }
        }
        if u.headers.len() > 32 {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "LLM upstream '{}' declares more than 32 custom headers",
                    u.id
                ),
            });
        }
        let mut seen_hdrs = HashSet::with_capacity(u.headers.len());
        for h in &mut u.headers {
            trim_in_place(&mut h.name);
            trim_in_place(&mut h.value);
            if h.name.is_empty()
                || h.name.len() > 128
                || !h.name.bytes().all(|b| {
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
            {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' has invalid custom header name '{}'",
                        u.id, h.name
                    ),
                });
            }
            let low = h.name.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "host"
                    | "content-length"
                    | "transfer-encoding"
                    | "connection"
                    | "te"
                    | "upgrade"
                    | "keep-alive"
                    | "proxy-connection"
            ) {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' cannot override managed header '{}'",
                        u.id, h.name
                    ),
                });
            }
            if !seen_hdrs.insert(low) {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' declares duplicate custom header '{}'",
                        u.id, h.name
                    ),
                });
            }
            if h.value.is_empty() || h.value.bytes().any(|b| b == b'\r' || b == b'\n') {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "LLM upstream '{}' custom header '{}' has empty or invalid value",
                        u.id, h.name
                    ),
                });
            }
        }
        if !(500..=600_000).contains(&u.ttft_timeout_ms) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "LLM upstream '{}' ttft_timeout_ms must be between 500 and 600000",
                    u.id
                ),
            });
        }
    }

    if cfg.ai_models.len() > velda_ai::auth::MAX_AI_MODELS {
        return Err(SyncError::Validation {
            domain: "ai".into(),
            reason: format!(
                "AI Gateway declares {} models (max {})",
                cfg.ai_models.len(),
                velda_ai::auth::MAX_AI_MODELS
            ),
        });
    }

    let mut seen_models = HashSet::with_capacity(cfg.ai_models.len());
    for m in &mut cfg.ai_models {
        trim_in_place(&mut m.id);
        trim_in_place(&mut m.model_name);
        trim_in_place(&mut m.llm_upstream_id);
        if m.id.is_empty() || m.model_name.is_empty() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: "AI model requires non-empty 'id' and 'model_name'".into(),
            });
        }
        if !seen_models.insert(m.id.clone()) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("Duplicate AI model ID '{}'", m.id),
            });
        }
        if !seen_upstreams.contains(&m.llm_upstream_id) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "AI model '{}' references unknown llm_upstream_id '{}'",
                    m.id, m.llm_upstream_id
                ),
            });
        }
        if let Some(ref mut g) = m.guardrail {
            g.action = g.action.trim().to_ascii_lowercase();
            if velda_ai::guardrail::GuardrailAction::from_str_opt(&g.action).is_none() {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' guardrail.action '{}' must be 'block' or 'redact'",
                        m.id, g.action
                    ),
                });
            }
            let mut clean_terms = Vec::with_capacity(g.blocked_terms.len());
            let mut seen_terms = HashSet::with_capacity(g.blocked_terms.len());
            for raw in &g.blocked_terms {
                let t = raw.trim();
                if t.is_empty() {
                    continue;
                }
                if t.len() > velda_ai::guardrail::GUARDRAIL_MAX_TERM_LEN {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' guardrail blocked term exceeds {} bytes",
                            m.id,
                            velda_ai::guardrail::GUARDRAIL_MAX_TERM_LEN
                        ),
                    });
                }
                if seen_terms.insert(t.to_ascii_lowercase()) {
                    clean_terms.push(t.to_string());
                }
            }
            if clean_terms.len() > velda_ai::guardrail::GUARDRAIL_MAX_BLOCKED_TERMS {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' guardrail exceeds max {} blocked terms",
                        m.id,
                        velda_ai::guardrail::GUARDRAIL_MAX_BLOCKED_TERMS
                    ),
                });
            }
            g.blocked_terms = clean_terms;
        }
        if let Some(ref mut c) = m.cache
            && c.enabled
        {
            if c.exact_max_bytes < velda_ai::cache::CACHE_MIN_EXACT_BYTES
                || c.exact_max_bytes > velda_ai::cache::CACHE_MAX_EXACT_BYTES
            {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' cache.exact_max_bytes must be between {} and {}",
                        m.id,
                        velda_ai::cache::CACHE_MIN_EXACT_BYTES,
                        velda_ai::cache::CACHE_MAX_EXACT_BYTES
                    ),
                });
            }
            if c.ttl_secs == 0 || c.ttl_secs > velda_ai::cache::CACHE_MAX_TTL_SECS {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' cache.ttl_secs must be between 1 and {}",
                        m.id,
                        velda_ai::cache::CACHE_MAX_TTL_SECS
                    ),
                });
            }
            if c.semantic_enabled {
                let emb_mid = c.embedding_model_id.as_deref().map(str::trim).unwrap_or("");
                let vetp_id = c.vector_etp_id.as_deref().map(str::trim).unwrap_or("");
                if emb_mid.is_empty() || vetp_id.is_empty() {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' semantic cache requires non-empty 'embedding_model_id' and 'vector_etp_id'",
                            m.id
                        ),
                    });
                }
                if emb_mid == m.id {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' semantic cache cannot reference itself as embedding_model_id",
                            m.id
                        ),
                    });
                }
                let Some(sim) = c.similarity_threshold else {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' semantic cache requires explicit 'similarity_threshold'",
                            m.id
                        ),
                    });
                };
                if !sim.is_finite()
                    || sim < velda_ai::cache::CACHE_MIN_THRESHOLD
                    || sim > velda_ai::cache::CACHE_MAX_THRESHOLD
                {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' cache.similarity_threshold must be between {:.2} and {:.4}",
                            m.id,
                            velda_ai::cache::CACHE_MIN_THRESHOLD,
                            velda_ai::cache::CACHE_MAX_THRESHOLD
                        ),
                    });
                }
                let Some(max_cands) = c.max_semantic_candidates else {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' semantic cache requires explicit 'max_semantic_candidates'",
                            m.id
                        ),
                    });
                };
                if !(velda_ai::cache::CACHE_MIN_SEMANTIC_CANDIDATES
                    ..=velda_ai::cache::CACHE_MAX_SEMANTIC_CANDIDATES)
                    .contains(&max_cands)
                {
                    return Err(SyncError::Validation {
                        domain: "ai".into(),
                        reason: format!(
                            "AI model '{}' cache.max_semantic_candidates must be between {} and {}",
                            m.id,
                            velda_ai::cache::CACHE_MIN_SEMANTIC_CANDIDATES,
                            velda_ai::cache::CACHE_MAX_SEMANTIC_CANDIDATES
                        ),
                    });
                }
                c.embedding_model_id = Some(emb_mid.to_string());
                c.vector_etp_id = Some(vetp_id.to_string());
            }
        }
    }

    for m in &cfg.ai_models {
        if let Some(ref c) = m.cache
            && c.enabled
            && c.semantic_enabled
        {
            let emb_mid = c.embedding_model_id.as_deref().unwrap_or("");
            if !seen_models.contains(emb_mid) {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' semantic cache references unknown embedding_model_id '{}'",
                        m.id, emb_mid
                    ),
                });
            }
        }
    }

    if cfg.ai_keys.len() > velda_ai::auth::MAX_AI_KEYS {
        return Err(SyncError::Validation {
            domain: "ai".into(),
            reason: format!(
                "AI Gateway declares {} keys (max {})",
                cfg.ai_keys.len(),
                velda_ai::auth::MAX_AI_KEYS
            ),
        });
    }

    let mut seen_hashes = HashSet::with_capacity(cfg.ai_keys.len());
    for k in &mut cfg.ai_keys {
        trim_in_place(&mut k.key_hash_hex);
        k.key_hash_hex.make_ascii_lowercase();
        if decode_hex_32(&k.key_hash_hex).is_none() {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: "AI key has invalid key_hash_hex (must be 64 hex chars)".into(),
            });
        }
        if k.expires_at_unix == 0 {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!(
                    "AI key '{}' requires non-zero expires_at_unix (permanent keys are forbidden)",
                    &k.key_hash_hex[..12]
                ),
            });
        }
        if !seen_hashes.insert(k.key_hash_hex.clone()) {
            return Err(SyncError::Validation {
                domain: "ai".into(),
                reason: format!("Duplicate AI key hash '{}'", &k.key_hash_hex[..12]),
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
    let models: HashMap<&str, &AiModelSyncConfig> =
        ai.ai_models.iter().map(|m| (m.id.as_str(), m)).collect();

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
        let mut seen_wire_names: HashSet<&str> = HashSet::with_capacity(ai_cfg.model_ids.len());
        for model_id in &ai_cfg.model_ids {
            let Some(m) = models.get(model_id.as_str()) else {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' references unknown model_id '{}'",
                        l.id, model_id
                    ),
                });
            };
            if !seen_wire_names.insert(m.model_name.as_str()) {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' exposes duplicate model_name '{}' via model '{}'",
                        l.id, m.model_name, m.id
                    ),
                });
            }
            if !upstreams.contains_key(m.llm_upstream_id.as_str()) {
                return Err(SyncError::Validation {
                    domain: "listeners".into(),
                    reason: format!(
                        "AI listener '{}' model '{}' references unknown llm_upstream_id '{}'",
                        l.id, m.id, m.llm_upstream_id
                    ),
                });
            }
        }
    }
    for m in &ai.ai_models {
        if let Some(ref cache) = m.cache
            && cache.enabled
            && cache.semantic_enabled
        {
            let emb_mid = cache.embedding_model_id.as_deref().unwrap_or("");
            let Some(emb_model_cfg) = models.get(emb_mid) else {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' semantic cache references unknown embedding_model_id '{}'",
                        m.id, emb_mid
                    ),
                });
            };
            if !upstreams.contains_key(emb_model_cfg.llm_upstream_id.as_str()) {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' embedding model '{}' references unknown llm_upstream_id '{}'",
                        m.id, emb_mid, emb_model_cfg.llm_upstream_id
                    ),
                });
            }
            let vetp = cache.vector_etp_id.as_deref().unwrap_or("");
            let Some(&vkind) = etp_kinds.get(vetp) else {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' semantic cache references unknown vector_etp_id '{}'",
                        m.id, vetp
                    ),
                });
            };
            if !velda_ai::is_allowed_quota_etp_kind_str(vkind) {
                return Err(SyncError::Validation {
                    domain: "ai".into(),
                    reason: format!(
                        "AI model '{}' semantic cache vector_etp_id '{}' has unsupported kind '{}'",
                        m.id, vetp, vkind
                    ),
                });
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
        cfg.ai_models.len().saturating_mul(128)
            + cfg.llm_upstreams.len().saturating_mul(256)
            + cfg.ai_keys.len().saturating_mul(96),
        cfg,
    )
}

pub fn unpack_ai_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, AiGatewaySyncConfig), SyncError> {
    unpack_vlda_artifact("ai", TAG_AI, Some(CURRENT_COMPILER_VERSION), bytes)
}
