use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use http::header::{HeaderName, HeaderValue};
use rustc_hash::FxHashMap;
use velda_ai::auth::{AiKeySpec, AiKeyTable, format_key_hash_id};
use velda_ai::cache::{AiCacheSpec, AiCacheWriteQueue, AiPromptCache};
use velda_ai::etp_store::{AiCacheStore, AiQuotaStore, QuotaSyncOp};
use velda_ai::guardrail::{AiGuardrailEngine, AiGuardrailSpec, GuardrailAction};
use velda_ai::quota::{AiQuotaLedger, SyncBatchItem};
use velda_ai::router::{
    AiModelTable, LlmEndpointSpec, LlmUpstreamSpec, ModelMappingSpec, NO_MODEL_CACHE,
    NO_MODEL_GUARDRAIL, NO_MODEL_QUOTA,
};
use velda_etp::EtpRegistry;
use velda_rdma::RdmaConfig;
use velda_sync::domain::ai::{AiGatewaySyncConfig, AiGuardrailConfig, decode_hex_32};
use velda_sync::domain::listener::ListenerConfig;

use crate::error::EdgeError;
use crate::upstream::ai::{AiTransportKind, AiUpstream, AiUpstreamConfig};

const QUOTA_COALESCE_MS: u64 = 5;
const CACHE_WRITE_COALESCE_MS: u64 = 5;
const QUOTA_RECONCILE_MS: u64 = 1_000;
const QUOTA_FULL_RECONCILE_EVERY: u32 = 10;
const LLM_HEALTH_PROBE_SECS: u64 = 2;

#[derive(Clone, PartialEq, Eq)]
struct AiCacheReuseKey {
    exact_max_bytes: usize,
    ttl_secs: u64,
    semantic_enabled: bool,
    similarity_threshold_bits: u32,
    max_semantic_candidates: usize,
    charge_quota_on_hit: bool,
    embedding_upstream_id: Box<str>,
    embedding_model: Box<str>,
}

pub struct AiCacheRuntime {
    pub cache: Arc<AiPromptCache>,
    pub embedding_upstream: Option<Arc<AiUpstream>>,
    pub embedding_model: Box<str>,
    pub store: Option<Arc<AiCacheStore>>,
    pub write_queue: Option<Arc<AiCacheWriteQueue>>,
    reuse_key: AiCacheReuseKey,
}

fn keys_preserve_tenant_indices(prev: &AiKeyTable, next: &AiKeyTable) -> bool {
    let prev_entries = &prev.entries;
    let next_entries = &next.entries;
    if next_entries.len() < prev_entries.len() {
        return false;
    }
    prev_entries
        .iter()
        .zip(next_entries.iter())
        .all(|(a, b)| a.key_hash == b.key_hash)
}

fn build_guardrail_engine(
    model_id: &str,
    g: &AiGuardrailConfig,
) -> Result<Option<Arc<AiGuardrailEngine>>, EdgeError> {
    if !g.enabled {
        return Ok(None);
    }
    let Some(action) = GuardrailAction::from_str_opt(&g.action) else {
        return Err(EdgeError::InvalidConfig {
            detail: format!(
                "AI model '{}' has invalid guardrail.action '{}'",
                model_id, g.action
            ),
        });
    };
    let engine = AiGuardrailEngine::build(&AiGuardrailSpec {
        enabled: true,
        action,
        scan_output: g.scan_output,
        detect_secrets: g.detect_secrets,
        detect_pii: g.detect_pii,
        detect_prompt_injection: g.detect_prompt_injection,
        blocked_terms: g.blocked_terms.clone(),
    });
    Ok(engine.enabled.then(|| Arc::new(engine)))
}

#[repr(C, align(64))]
pub struct AiListenerRuntime {
    pub models: AiModelTable,
    pub upstreams: Box<[Arc<AiUpstream>]>,
    pub ledger: Arc<AiQuotaLedger>,
    pub model_ledger: Arc<AiQuotaLedger>,
    pub max_body_bytes: usize,
    pub idle_timeout: Duration,
}

const _: () = {
    assert!(std::mem::align_of::<AiListenerRuntime>() == 64);
    assert!(std::mem::size_of::<AiListenerRuntime>() <= 128);
};

impl std::fmt::Debug for AiListenerRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiListenerRuntime")
            .field("mappings_count", &self.models.mappings.len())
            .field("upstreams_count", &self.upstreams.len())
            .finish()
    }
}

pub struct AiGatewayRuntime {
    pub keys: Arc<AiKeyTable>,
    pub listeners: FxHashMap<u32, Arc<AiListenerRuntime>>,
    pub model_guardrails: Box<[Arc<AiGuardrailEngine>]>,
    pub model_caches: Box<[Arc<AiCacheRuntime>]>,
    cache_by_model_id: HashMap<Box<str>, usize>,
    all_upstreams: Box<[Arc<AiUpstream>]>,
    bg_alive: Arc<AtomicBool>,
}

impl Default for AiGatewayRuntime {
    fn default() -> Self {
        Self {
            keys: Arc::new(AiKeyTable::build(&[], &[], 0)),
            listeners: FxHashMap::default(),
            model_guardrails: Box::new([]),
            model_caches: Box::new([]),
            cache_by_model_id: HashMap::new(),
            all_upstreams: Box::new([]),
            bg_alive: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl AiGatewayRuntime {
    #[inline(always)]
    pub fn guardrail_for(&self, guardrail_idx: u16) -> Option<&AiGuardrailEngine> {
        if guardrail_idx == NO_MODEL_GUARDRAIL {
            return None;
        }
        self.model_guardrails
            .get(guardrail_idx as usize)
            .map(Arc::as_ref)
    }

    #[inline(always)]
    pub fn cache_for(&self, cache_idx: u16) -> Option<&Arc<AiCacheRuntime>> {
        if cache_idx == NO_MODEL_CACHE {
            return None;
        }
        self.model_caches.get(cache_idx as usize)
    }
}

impl Drop for AiGatewayRuntime {
    fn drop(&mut self) {
        self.bg_alive.store(false, Ordering::Release);
    }
}

impl std::fmt::Debug for AiGatewayRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiGatewayRuntime")
            .field("keys_count", &self.keys.entries.len())
            .field("listeners_count", &self.listeners.len())
            .field("upstreams_count", &self.all_upstreams.len())
            .finish()
    }
}

fn resolve_endpoint_addr(raw: &str) -> Result<SocketAddr, EdgeError> {
    if let Ok(sa) = raw.parse::<SocketAddr>() {
        return Ok(sa);
    }
    raw.to_socket_addrs()
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Failed to resolve LLM endpoint '{raw}': {e}"),
        })?
        .next()
        .ok_or_else(|| EdgeError::InvalidConfig {
            detail: format!("LLM endpoint '{raw}' resolved to no addresses"),
        })
}

fn build_ai_upstream(
    u: &velda_sync::domain::ai::LlmUpstreamSyncConfig,
    keyring: &velda_seal::SealKeyring,
    num_lanes: usize,
) -> Result<Arc<AiUpstream>, EdgeError> {
    let mut ep_specs = Vec::with_capacity(u.endpoints.len());
    for ep in &u.endpoints {
        ep_specs.push(LlmEndpointSpec {
            addr: resolve_endpoint_addr(&ep.address)?,
            weight: ep.weight,
        });
    }

    let aad = velda_seal::aad_llm_upstream(&u.id);
    let mut h1_headers = Vec::new();
    let mut h2_headers = Vec::with_capacity(u.headers.len());
    for h in &u.headers {
        let mut plain = if velda_seal::is_sealed(&h.value) {
            keyring
                .unseal_string(&h.value, aad.as_bytes())
                .map_err(|e| EdgeError::InvalidConfig {
                    detail: format!(
                        "Failed to unseal llm_upstream '{}' header '{}': {e}",
                        u.id, h.name
                    ),
                })?
        } else {
            h.value.clone()
        };
        let hdr_name =
            HeaderName::from_bytes(h.name.as_bytes()).map_err(|_| EdgeError::InvalidConfig {
                detail: format!(
                    "Invalid header name '{}' on llm_upstream '{}'",
                    h.name, u.id
                ),
            })?;
        let hdr_val =
            HeaderValue::from_bytes(plain.as_bytes()).map_err(|_| EdgeError::InvalidConfig {
                detail: format!(
                    "Invalid header value for '{}' on llm_upstream '{}'",
                    h.name, u.id
                ),
            })?;
        h1_headers.extend_from_slice(b"\r\n");
        h1_headers.extend_from_slice(h.name.as_bytes());
        h1_headers.extend_from_slice(b": ");
        h1_headers.extend_from_slice(plain.as_bytes());
        h2_headers.push((hdr_name, hdr_val));
        // SAFETY: zeroize temporary unsealed String before drop.
        unsafe { velda_seal::wipe_bytes(plain.as_bytes_mut()) };
    }

    let host_header = u
        .endpoints
        .first()
        .map(|e| e.address.as_str())
        .unwrap_or("")
        .to_string();
    let transport = if u.transport.eq_ignore_ascii_case("http2") {
        AiTransportKind::Http2
    } else if u.transport.eq_ignore_ascii_case("rdma") {
        AiTransportKind::Rdma
    } else {
        AiTransportKind::Http1
    };
    let rdma = if transport == AiTransportKind::Rdma {
        Some(RdmaConfig::default())
    } else {
        None
    };

    Ok(Arc::new(AiUpstream::new(AiUpstreamConfig {
        id: u.id.clone().into_boxed_str(),
        pool_spec: LlmUpstreamSpec {
            endpoints: ep_specs,
            kv_cache_affinity: u.kv_cache_affinity,
            max_inflight_per_endpoint: u.max_inflight_per_endpoint,
        },
        transport,
        rdma,
        host_header: host_header.into_boxed_str(),
        base_path: u
            .base_path
            .trim_end_matches('/')
            .to_string()
            .into_boxed_str(),
        ttft_timeout: Duration::from_millis(u.ttft_timeout_ms),
        h1_headers: h1_headers.into_boxed_slice(),
        h2_headers: h2_headers.into_boxed_slice(),
        shard_count: num_lanes,
    })))
}

impl AiGatewayRuntime {
    pub fn build(
        listeners_cfg: &[ListenerConfig],
        ai_cfg: &AiGatewaySyncConfig,
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
        prev: Option<&Self>,
    ) -> Result<Self, EdgeError> {
        let model_id_refs: Vec<&str> = ai_cfg.ai_models.iter().map(|m| m.id.as_str()).collect();
        let model_by_id: HashMap<&str, usize> = ai_cfg
            .ai_models
            .iter()
            .enumerate()
            .map(|(idx, m)| (m.id.as_str(), idx))
            .collect();

        let mut key_specs = Vec::with_capacity(ai_cfg.ai_keys.len());
        for k in &ai_cfg.ai_keys {
            let Some(key_hash) = decode_hex_32(&k.key_hash_hex) else {
                return Err(EdgeError::InvalidConfig {
                    detail: "AI key has invalid key_hash_hex".into(),
                });
            };
            key_specs.push(AiKeySpec {
                key_hash,
                expires_at_unix: k.expires_at_unix,
                allowed_models: k.allowed_models.clone(),
                tokens_5h_limit: k.tokens_5h_limit,
                tokens_7d_limit: k.tokens_7d_limit,
                max_inflight: k.max_inflight,
            });
        }
        let base_sec = velda_core::clock::coarse_sec();
        let keys = Arc::new(AiKeyTable::build(&key_specs, &model_id_refs, base_sec));
        let prev_cache_eligible = prev.filter(|p| keys_preserve_tenant_indices(&p.keys, &keys));
        let num_lanes = velda_core::hardware::global_hardware_topology()
            .available_cores
            .max(1);

        let mut model_quota_limits: Vec<(u64, u64, u32)> = Vec::new();
        let mut model_quota_etp_keys: Vec<Box<str>> = Vec::new();
        let mut model_quota_idx_by_model: Vec<u32> = vec![NO_MODEL_QUOTA; ai_cfg.ai_models.len()];
        for (idx, m) in ai_cfg.ai_models.iter().enumerate() {
            if m.tokens_5h_limit > 0 || m.tokens_7d_limit > 0 || m.max_inflight > 0 {
                let q_idx = model_quota_limits.len() as u32;
                model_quota_limits.push((m.tokens_5h_limit, m.tokens_7d_limit, m.max_inflight));
                model_quota_etp_keys.push(format!("model_{}", m.id).into_boxed_str());
                model_quota_idx_by_model[idx] = q_idx;
            }
        }
        let model_quota_keys: Arc<[Box<str>]> = Arc::from(model_quota_etp_keys);

        let upstream_by_id: HashMap<&str, usize> = ai_cfg
            .llm_upstreams
            .iter()
            .enumerate()
            .map(|(idx, u)| (u.id.as_str(), idx))
            .collect();

        let mut built_upstreams: HashMap<usize, Arc<AiUpstream>> = HashMap::new();
        type EtpQuotaGroup = (Arc<AiQuotaStore>, Arc<AiQuotaLedger>, Arc<AiQuotaLedger>);
        let mut etp_groups: HashMap<String, EtpQuotaGroup> = HashMap::new();
        let mut cache_writers: Vec<(Arc<AiCacheStore>, Arc<AiCacheWriteQueue>, usize, u64)> =
            Vec::new();

        let mut model_guardrails: Vec<Arc<AiGuardrailEngine>> = Vec::new();
        let mut model_guardrail_idx_by_model: Vec<u16> =
            vec![NO_MODEL_GUARDRAIL; ai_cfg.ai_models.len()];
        let mut model_caches: Vec<Arc<AiCacheRuntime>> = Vec::new();
        let mut model_cache_idx_by_model: Vec<u16> = vec![NO_MODEL_CACHE; ai_cfg.ai_models.len()];
        let mut cache_by_model_id: HashMap<Box<str>, usize> = HashMap::new();

        for (m_idx, m) in ai_cfg.ai_models.iter().enumerate() {
            if let Some(ref g) = m.guardrail
                && let Some(engine) = build_guardrail_engine(&m.id, g)?
            {
                model_guardrail_idx_by_model[m_idx] = model_guardrails.len() as u16;
                model_guardrails.push(engine);
            }
            if let Some(ref c) = m.cache
                && c.enabled
            {
                let (
                    embedding_upstream,
                    embedding_upstream_id,
                    embedding_model,
                    store,
                    similarity_threshold,
                    max_semantic_candidates,
                ) = if c.semantic_enabled {
                    let Some(emb_mid) = c.embedding_model_id.as_deref().map(str::trim) else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache missing embedding_model_id",
                                m.id
                            ),
                        });
                    };
                    let Some(&emb_m_idx) = model_by_id.get(emb_mid) else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache references unknown embedding_model_id '{}'",
                                m.id, emb_mid
                            ),
                        });
                    };
                    let emb_model_cfg = &ai_cfg.ai_models[emb_m_idx];
                    let emb_uid = emb_model_cfg.llm_upstream_id.as_str();
                    let Some(&global_idx) = upstream_by_id.get(emb_uid) else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' embedding model '{}' references unknown llm_upstream_id '{}'",
                                m.id, emb_mid, emb_uid
                            ),
                        });
                    };
                    let emb_up = if let Some(existing_arc) = built_upstreams.get(&global_idx) {
                        Arc::clone(existing_arc)
                    } else {
                        let built = build_ai_upstream(
                            &ai_cfg.llm_upstreams[global_idx],
                            keyring,
                            num_lanes,
                        )?;
                        built_upstreams.insert(global_idx, Arc::clone(&built));
                        built
                    };
                    let Some(vetp_id) = c.vector_etp_id.as_deref().map(str::trim) else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache missing vector_etp_id",
                                m.id
                            ),
                        });
                    };
                    let Some(etp_inst) = etp_registry.entries.get(vetp_id).cloned() else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache references unknown vector_etp_id '{}'",
                                m.id, vetp_id
                            ),
                        });
                    };
                    let cache_store = Arc::new(
                        AiCacheStore::new(etp_inst)
                            .map_err(|detail| EdgeError::InvalidConfig { detail })?,
                    );
                    let Some(sim) = c.similarity_threshold else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache missing similarity_threshold",
                                m.id
                            ),
                        });
                    };
                    let Some(max_cands) = c.max_semantic_candidates else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI model '{}' semantic cache missing max_semantic_candidates",
                                m.id
                            ),
                        });
                    };
                    (
                        Some(emb_up),
                        emb_uid.to_string().into_boxed_str(),
                        emb_model_cfg.model_name.clone().into_boxed_str(),
                        Some(cache_store),
                        sim,
                        max_cands,
                    )
                } else {
                    (
                        None,
                        String::new().into_boxed_str(),
                        String::new().into_boxed_str(),
                        None,
                        0.0,
                        0,
                    )
                };

                let write_queue = store.as_ref().map(|s| {
                    let q = Arc::new(AiCacheWriteQueue::new(num_lanes));
                    cache_writers.push((
                        Arc::clone(s),
                        Arc::clone(&q),
                        max_semantic_candidates,
                        c.ttl_secs,
                    ));
                    q
                });

                let reuse_key = AiCacheReuseKey {
                    exact_max_bytes: c.exact_max_bytes,
                    ttl_secs: c.ttl_secs,
                    semantic_enabled: c.semantic_enabled,
                    similarity_threshold_bits: similarity_threshold.to_bits(),
                    max_semantic_candidates,
                    charge_quota_on_hit: c.charge_quota_on_hit,
                    embedding_upstream_id,
                    embedding_model: embedding_model.clone(),
                };
                let prompt_cache = prev_cache_eligible
                    .and_then(|p| {
                        p.cache_by_model_id
                            .get(m.id.as_str())
                            .and_then(|&prev_idx| p.model_caches.get(prev_idx))
                    })
                    .filter(|pc| pc.reuse_key == reuse_key)
                    .map(|pc| Arc::clone(&pc.cache))
                    .unwrap_or_else(|| {
                        Arc::new(AiPromptCache::new(&AiCacheSpec {
                            enabled: true,
                            exact_max_bytes: c.exact_max_bytes,
                            ttl_secs: c.ttl_secs,
                            semantic_enabled: c.semantic_enabled,
                            similarity_threshold,
                            max_semantic_candidates,
                            charge_quota_on_hit: c.charge_quota_on_hit,
                        }))
                    });

                let c_idx = model_caches.len();
                model_cache_idx_by_model[m_idx] = c_idx as u16;
                cache_by_model_id.insert(m.id.clone().into_boxed_str(), c_idx);
                model_caches.push(Arc::new(AiCacheRuntime {
                    cache: prompt_cache,
                    embedding_upstream,
                    embedding_model,
                    store,
                    write_queue,
                    reuse_key,
                }));
            }
        }

        let mut listeners = FxHashMap::default();

        for l in listeners_cfg {
            if !l.application.protocol.eq_ignore_ascii_case("ai") {
                continue;
            }
            let Some(ref l_ai) = l.ai else {
                return Err(EdgeError::InvalidConfig {
                    detail: format!("AI listener '{}' missing 'ai' config block", l.id),
                });
            };
            let etp_id_trimmed = l_ai.quota_etp_id.trim();
            let (ledger, model_ledger) = if let Some((_, existing_ledger, existing_model_ledger)) =
                etp_groups.get(etp_id_trimmed)
            {
                (
                    Arc::clone(existing_ledger),
                    Arc::clone(existing_model_ledger),
                )
            } else {
                let Some(etp_inst) = etp_registry.entries.get(etp_id_trimmed).cloned() else {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "AI listener '{}' references unknown quota_etp_id '{}'",
                            l.id, l_ai.quota_etp_id
                        ),
                    });
                };
                let store = Arc::new(
                    AiQuotaStore::new(etp_inst)
                        .map_err(|detail| EdgeError::InvalidConfig { detail })?,
                );
                let ledger = Arc::new(AiQuotaLedger::from_entries(&keys.entries, num_lanes));
                let m_ledger = Arc::new(AiQuotaLedger::from_limits(&model_quota_limits, num_lanes));
                etp_groups.insert(
                    etp_id_trimmed.to_string(),
                    (store, Arc::clone(&ledger), Arc::clone(&m_ledger)),
                );
                (ledger, m_ledger)
            };

            let mut local_upstream_map: HashMap<usize, u16> = HashMap::new();
            let mut listener_upstreams: Vec<Arc<AiUpstream>> = Vec::new();
            let mut mappings: Vec<ModelMappingSpec> = Vec::with_capacity(l_ai.model_ids.len());

            for model_slug in &l_ai.model_ids {
                let Some(&m_global_idx) = model_by_id.get(model_slug.as_str()) else {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "AI listener '{}' references unknown model_id '{}'",
                            l.id, model_slug
                        ),
                    });
                };
                let model_cfg = &ai_cfg.ai_models[m_global_idx];
                let Some(&global_idx) = upstream_by_id.get(model_cfg.llm_upstream_id.as_str())
                else {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "AI model '{}' references unknown llm_upstream '{}'",
                            model_cfg.id, model_cfg.llm_upstream_id
                        ),
                    });
                };
                let local_idx = if let Some(&existing) = local_upstream_map.get(&global_idx) {
                    existing
                } else {
                    let ai_up = if let Some(existing_arc) = built_upstreams.get(&global_idx) {
                        Arc::clone(existing_arc)
                    } else {
                        let built = build_ai_upstream(
                            &ai_cfg.llm_upstreams[global_idx],
                            keyring,
                            num_lanes,
                        )?;
                        built_upstreams.insert(global_idx, Arc::clone(&built));
                        built
                    };

                    let idx_u16 = listener_upstreams.len() as u16;
                    listener_upstreams.push(ai_up);
                    local_upstream_map.insert(global_idx, idx_u16);
                    idx_u16
                };

                mappings.push(ModelMappingSpec {
                    model: model_cfg.model_name.clone(),
                    model_id: m_global_idx as u8,
                    upstream_idx: local_idx,
                    guardrail_idx: model_guardrail_idx_by_model[m_global_idx],
                    cache_idx: model_cache_idx_by_model[m_global_idx],
                    quota_idx: model_quota_idx_by_model[m_global_idx],
                });
            }

            let models = AiModelTable::build(&mappings, listener_upstreams.len());
            let max_body_bytes = l_ai.max_body_bytes;
            let idle_timeout = Duration::from_millis(l_ai.idle_timeout_ms);

            listeners.insert(
                l.listener_id(),
                Arc::new(AiListenerRuntime {
                    models,
                    upstreams: listener_upstreams.into_boxed_slice(),
                    ledger,
                    model_ledger,
                    max_body_bytes,
                    idle_timeout,
                }),
            );
        }

        let all_upstreams: Box<[Arc<AiUpstream>]> = built_upstreams.into_values().collect();
        let bg_alive = Arc::new(AtomicBool::new(!listeners.is_empty()));
        if !listeners.is_empty()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            for (_, (store, ledger, model_ledger)) in etp_groups {
                let bg_flag = Arc::clone(&bg_alive);
                let bg_keys = Arc::clone(&keys);
                let bg_model_keys = Arc::clone(&model_quota_keys);
                handle.spawn(async move {
                    run_quota_ledger_sync_loop(
                        bg_flag,
                        bg_keys,
                        bg_model_keys,
                        store,
                        ledger,
                        model_ledger,
                    )
                    .await;
                });
            }

            let bg_flag = Arc::clone(&bg_alive);
            let bg_upstreams: Vec<Arc<AiUpstream>> = all_upstreams.to_vec();
            handle.spawn(async move {
                run_llm_health_probe_loop(bg_flag, bg_upstreams).await;
            });

            for (store, queue, max_cands, ttl_secs) in cache_writers {
                let bg_flag = Arc::clone(&bg_alive);
                handle.spawn(async move {
                    run_cache_write_loop(bg_flag, store, queue, max_cands, ttl_secs).await;
                });
            }
        }

        Ok(Self {
            keys,
            listeners,
            model_guardrails: model_guardrails.into_boxed_slice(),
            model_caches: model_caches.into_boxed_slice(),
            cache_by_model_id,
            all_upstreams,
            bg_alive,
        })
    }

    pub async fn prewarm_lane(&self, lane: usize, driver_runtime: Option<&tokio::runtime::Handle>) {
        for up in self.all_upstreams.iter() {
            up.prewarm_lane(lane, driver_runtime).await;
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        for up in self.all_upstreams.iter() {
            up.reclaim_lane(lane);
        }
    }
}

struct SyncTargets<'a> {
    keys: &'a AiKeyTable,
    model_keys: &'a [Box<str>],
    store: &'a AiQuotaStore,
    ledger: &'a AiQuotaLedger,
    model_ledger: &'a AiQuotaLedger,
}

struct SyncScratch {
    batch: Vec<SyncBatchItem>,
    model_batch: Vec<SyncBatchItem>,
    hex_ids: Vec<[u8; 32]>,
    used_out: Vec<i64>,
}

async fn sync_ledger_once(
    targets: &SyncTargets<'_>,
    force_all: bool,
    allow_idle_ping: bool,
    scratch: &mut SyncScratch,
) {
    let now_unix = velda_core::clock::coarse_sec();
    targets
        .ledger
        .collect_sync_batch(now_unix, force_all, &mut scratch.batch);
    targets
        .model_ledger
        .collect_sync_batch(now_unix, force_all, &mut scratch.model_batch);
    if scratch.batch.is_empty() && scratch.model_batch.is_empty() {
        if allow_idle_ping {
            let ok = targets.store.ping().await.is_ok();
            targets.ledger.mark_ping_result(ok);
            targets.model_ledger.mark_ping_result(ok);
        }
        return;
    }

    if !scratch.batch.is_empty() {
        let entries = &targets.keys.entries;
        scratch.hex_ids.resize(scratch.batch.len(), [0u8; 32]);
        for (i, item) in scratch.batch.iter().enumerate() {
            let _ = format_key_hash_id(
                &entries[item.key_idx as usize].key_hash,
                &mut scratch.hex_ids[i],
            );
        }
        let ops: Vec<QuotaSyncOp<'_>> = scratch
            .batch
            .iter()
            .enumerate()
            .map(|(i, item)| {
                // SAFETY: `format_key_hash_id` wrote 32 valid ASCII lowercase hex bytes.
                let key_id = unsafe { std::str::from_utf8_unchecked(&scratch.hex_ids[i]) };
                QuotaSyncOp {
                    key_id,
                    window: item.kind,
                    bucket_id: item.bucket_id,
                    delta: item.delta,
                    set_expire: item.set_expire,
                }
            })
            .collect();

        match targets.store.sync_batch(&ops, &mut scratch.used_out).await {
            Ok(()) if scratch.used_out.len() == scratch.batch.len() => {
                for (item, &used) in scratch.batch.iter().zip(scratch.used_out.iter()) {
                    targets.ledger.apply_sync_result(*item, used);
                }
            }
            _ => {
                targets.ledger.mark_sync_failure(&scratch.batch);
            }
        }
    }

    if !scratch.model_batch.is_empty() {
        let ops: Vec<QuotaSyncOp<'_>> = scratch
            .model_batch
            .iter()
            .map(|item| QuotaSyncOp {
                key_id: &targets.model_keys[item.key_idx as usize],
                window: item.kind,
                bucket_id: item.bucket_id,
                delta: item.delta,
                set_expire: item.set_expire,
            })
            .collect();

        match targets.store.sync_batch(&ops, &mut scratch.used_out).await {
            Ok(()) if scratch.used_out.len() == scratch.model_batch.len() => {
                for (item, &used) in scratch.model_batch.iter().zip(scratch.used_out.iter()) {
                    targets.model_ledger.apply_sync_result(*item, used);
                }
            }
            _ => {
                targets.model_ledger.mark_sync_failure(&scratch.model_batch);
            }
        }
    }
}

async fn run_quota_ledger_sync_loop(
    alive: Arc<AtomicBool>,
    keys: Arc<AiKeyTable>,
    model_keys: Arc<[Box<str>]>,
    store: Arc<AiQuotaStore>,
    ledger: Arc<AiQuotaLedger>,
    model_ledger: Arc<AiQuotaLedger>,
) {
    let targets = SyncTargets {
        keys: &keys,
        model_keys: &model_keys,
        store: &store,
        ledger: &ledger,
        model_ledger: &model_ledger,
    };
    let mut scratch = SyncScratch {
        batch: Vec::with_capacity(keys.entries.len() * 2),
        model_batch: Vec::with_capacity(model_keys.len() * 2),
        hex_ids: Vec::with_capacity(keys.entries.len() * 2),
        used_out: Vec::with_capacity((keys.entries.len() + model_keys.len()) * 2),
    };

    sync_ledger_once(&targets, true, false, &mut scratch).await;

    let mut reconcile = tokio::time::interval(Duration::from_millis(QUOTA_RECONCILE_MS));
    reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    reconcile.tick().await;
    let mut periodic_ticks: u32 = 0;

    while alive.load(Ordering::Acquire) {
        let (force_all, allow_idle_ping) = tokio::select! {
            _ = ledger.wait_sync_signal() => {
                tokio::time::sleep(Duration::from_millis(QUOTA_COALESCE_MS)).await;
                (false, false)
            }
            _ = model_ledger.wait_sync_signal() => {
                tokio::time::sleep(Duration::from_millis(QUOTA_COALESCE_MS)).await;
                (false, false)
            }
            _ = reconcile.tick() => {
                periodic_ticks = periodic_ticks.wrapping_add(1);
                let full = periodic_ticks.is_multiple_of(QUOTA_FULL_RECONCILE_EVERY);
                (full, true)
            }
        };
        if !alive.load(Ordering::Acquire) {
            break;
        }
        sync_ledger_once(&targets, force_all, allow_idle_ping, &mut scratch).await;
    }
}

async fn run_llm_health_probe_loop(alive: Arc<AtomicBool>, upstreams: Vec<Arc<AiUpstream>>) {
    let mut interval = tokio::time::interval(Duration::from_secs(LLM_HEALTH_PROBE_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while alive.load(Ordering::Acquire) {
        interval.tick().await;
        if !alive.load(Ordering::Acquire) {
            break;
        }
        for up in &upstreams {
            for ep in up.selector.endpoints.iter() {
                let ok = tokio::time::timeout(
                    Duration::from_secs(LLM_HEALTH_PROBE_SECS),
                    tokio::net::TcpStream::connect(ep.addr),
                )
                .await
                .is_ok_and(|r| r.is_ok());
                ep.set_healthy(ok);
            }
        }
    }
}

async fn run_cache_write_loop(
    alive: Arc<AtomicBool>,
    store: Arc<AiCacheStore>,
    queue: Arc<AiCacheWriteQueue>,
    max_candidates: usize,
    ttl_secs: u64,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(CACHE_WRITE_COALESCE_MS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut batch = Vec::with_capacity(64);

    while alive.load(Ordering::Acquire) {
        interval.tick().await;
        if !alive.load(Ordering::Acquire) {
            break;
        }
        queue.drain_all(&mut batch);
        if !batch.is_empty() {
            let _ = store
                .put_semantic_batch(&batch, max_candidates, ttl_secs)
                .await;
            batch.clear();
        }
    }
}
