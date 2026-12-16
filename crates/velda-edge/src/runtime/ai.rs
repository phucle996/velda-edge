use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rustc_hash::FxHashMap;
use velda_ai::auth::{AiKeySpec, AiKeyTable, format_key_hash_id};
use velda_ai::cache::{AiCacheSpec, AiCacheWriteQueue, AiPromptCache};
use velda_ai::etp_store::{AiCacheStore, AiQuotaStore, QuotaSyncOp};
use velda_ai::guardrail::{AiGuardrailEngine, AiGuardrailSpec, GuardrailAction};
use velda_ai::quota::{AiQuotaLedger, SyncBatchItem};
use velda_ai::router::{
    AiModelTable, LlmEndpointSpec, LlmUpstreamSpec, ModelMappingSpec, NO_MODEL_GUARDRAIL,
    NO_MODEL_QUOTA,
};
use velda_etp::EtpRegistry;
use velda_rdma::RdmaConfig;
use velda_sync::domain::ai::{AiGatewaySyncConfig, decode_hex_32};
use velda_sync::domain::listener::ListenerConfig;
use velda_tls::{ClientTlsConfig, TlsClientEngine};

use crate::error::EdgeError;
use crate::upstream::ai::{AiTransportKind, AiUpstream, AiUpstreamConfig};

const QUOTA_COALESCE_MS: u64 = 5;
const CACHE_WRITE_COALESCE_MS: u64 = 5;
const QUOTA_RECONCILE_MS: u64 = 1_000;
const QUOTA_FULL_RECONCILE_EVERY: u32 = 10;
const LLM_HEALTH_PROBE_SECS: u64 = 2;

#[derive(Clone, PartialEq, Eq)]
struct AiCacheReuseKey {
    l1_max_bytes: usize,
    ttl_secs: u64,
    semantic_enabled: bool,
    similarity_threshold_bits: u32,
    max_l2_candidates: usize,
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
    let prev_entries = prev.entries();
    let next_entries = next.entries();
    if next_entries.len() < prev_entries.len() {
        return false;
    }
    prev_entries
        .iter()
        .zip(next_entries.iter())
        .all(|(a, b)| a.key_hash == b.key_hash)
}

#[repr(C, align(64))]
pub struct AiListenerRuntime {
    pub models: AiModelTable,
    pub upstreams: Box<[Arc<AiUpstream>]>,
    pub ledger: Arc<AiQuotaLedger>,
    pub model_ledger: Arc<AiQuotaLedger>,
    pub max_body_bytes: usize,
    pub idle_timeout: Duration,
    pub listener_id: Box<str>,
    pub quota_etp_id: Box<str>,
    pub guardrail: Option<Arc<AiGuardrailEngine>>,
    pub model_guardrails: Box<[Arc<AiGuardrailEngine>]>,
    pub cache: Option<Arc<AiCacheRuntime>>,
}

impl AiListenerRuntime {
    #[inline(always)]
    pub fn guardrail_for(&self, guardrail_idx: u16) -> Option<&AiGuardrailEngine> {
        if guardrail_idx != NO_MODEL_GUARDRAIL
            && let Some(g) = self.model_guardrails.get(guardrail_idx as usize)
        {
            return Some(g.as_ref());
        }
        self.guardrail.as_deref()
    }
}

const _: () = {
    assert!(std::mem::align_of::<AiListenerRuntime>() == 64);
    assert!(std::mem::size_of::<AiListenerRuntime>() <= 192);
};

impl std::fmt::Debug for AiListenerRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiListenerRuntime")
            .field("listener_id", &self.listener_id)
            .field("mappings_count", &self.models.mappings().len())
            .field("upstreams_count", &self.upstreams.len())
            .field("quota_etp_id", &self.quota_etp_id)
            .field("quota_lanes", &self.ledger.num_lanes())
            .finish()
    }
}

pub struct AiGatewayRuntime {
    pub keys: Arc<AiKeyTable>,
    pub listeners: FxHashMap<u32, Arc<AiListenerRuntime>>,
    all_upstreams: Box<[Arc<AiUpstream>]>,
    bg_alive: Arc<AtomicBool>,
}

impl Default for AiGatewayRuntime {
    fn default() -> Self {
        Self {
            keys: Arc::new(AiKeyTable::build(&[], &[])),
            listeners: FxHashMap::default(),
            all_upstreams: Box::new([]),
            bg_alive: Arc::new(AtomicBool::new(false)),
        }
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
            .field("keys_count", &self.keys.len())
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

fn host_part(addr: &str) -> &str {
    if let Some(rest) = addr.strip_prefix('[')
        && let Some((host, _)) = rest.split_once(']')
    {
        return host;
    }
    addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr)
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
            weight: ep.weight.max(1),
        });
    }

    let provider_api_key = match u.provider_api_key_sealed.as_deref() {
        Some(v) if !v.trim().is_empty() => {
            let mut plain = if velda_seal::is_sealed(v) {
                let aad = velda_seal::aad_llm_upstream(&u.id);
                keyring
                    .unseal_string(v, aad.as_bytes())
                    .map_err(|e| EdgeError::InvalidConfig {
                        detail: format!(
                            "Failed to unseal llm_upstream '{}' provider_api_key: {e}",
                            u.id
                        ),
                    })?
            } else {
                v.to_string()
            };
            let bytes = plain.as_bytes().to_vec();
            // SAFETY: zeroize temporary unsealed String before drop.
            unsafe { velda_seal::wipe_bytes(plain.as_bytes_mut()) };
            Some(bytes)
        }
        _ => None,
    };

    let first_addr = u
        .endpoints
        .first()
        .map(|e| e.address.as_str())
        .unwrap_or("");
    let sni = u
        .tls_sni
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| host_part(first_addr))
        .to_string();
    let host_header = if !sni.is_empty() && u.tls_enabled {
        sni.clone()
    } else {
        first_addr.to_string()
    };
    let transport = if u.transport.eq_ignore_ascii_case("http2") {
        AiTransportKind::Http2
    } else if u.transport.eq_ignore_ascii_case("rdma") {
        AiTransportKind::Rdma
    } else {
        AiTransportKind::Http1
    };
    let tls = if u.tls_enabled {
        let alpn = match transport {
            AiTransportKind::Http2 => vec!["h2".into()],
            AiTransportKind::Http1 | AiTransportKind::Rdma => vec!["http/1.1".into()],
        };
        let engine = TlsClientEngine::new(&[ClientTlsConfig {
            sni: vec![sni.clone()],
            versions: vec!["tls1.3".into(), "tls1.2".into()],
            alpn,
            ca_pem: None,
            client_cert_pem: None,
            client_key_pem: None,
            insecure_skip_verify: u.tls_insecure_skip_verify,
        }])
        .map_err(EdgeError::Tls)?;
        Some((Arc::new(engine), Arc::<str>::from(sni)))
    } else {
        None
    };
    let rdma = if transport == AiTransportKind::Rdma {
        Some(RdmaConfig::default())
    } else {
        None
    };

    Ok(Arc::new(AiUpstream::new(AiUpstreamConfig {
        pool_spec: LlmUpstreamSpec {
            id: u.id.clone(),
            endpoints: ep_specs,
            kv_cache_affinity: u.kv_cache_affinity,
            max_inflight_per_endpoint: u.max_inflight_per_endpoint,
            ttft_timeout_ms: u.ttft_timeout_ms,
        },
        transport,
        tls,
        rdma,
        host_header: host_header.into_boxed_str(),
        base_path: u
            .base_path
            .trim_end_matches('/')
            .to_string()
            .into_boxed_str(),
        ttft_timeout: Duration::from_millis(u.ttft_timeout_ms.max(1_000)),
        provider_api_key,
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
        let keys = Arc::new(AiKeyTable::build(&key_specs, &model_id_refs));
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
        let model_quota_keys = Arc::new(model_quota_etp_keys.into_boxed_slice());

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
                let ledger = Arc::new(AiQuotaLedger::from_entries(keys.entries(), num_lanes));
                let m_ledger = Arc::new(AiQuotaLedger::from_limits(&model_quota_limits, num_lanes));
                etp_groups.insert(
                    etp_id_trimmed.to_string(),
                    (store, Arc::clone(&ledger), Arc::clone(&m_ledger)),
                );
                (ledger, m_ledger)
            };

            let mut local_upstream_map: HashMap<usize, u16> = HashMap::new();
            let mut listener_upstreams: Vec<Arc<AiUpstream>> = Vec::new();
            let mut model_guardrails: Vec<Arc<AiGuardrailEngine>> = Vec::new();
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

                let guardrail_idx = model_cfg
                    .guardrail
                    .as_ref()
                    .and_then(|g| {
                        if !g.enabled {
                            return None;
                        }
                        let engine = AiGuardrailEngine::build(&AiGuardrailSpec {
                            enabled: g.enabled,
                            action: GuardrailAction::from_str_opt(&g.action)
                                .unwrap_or(GuardrailAction::Block),
                            scan_output: g.scan_output,
                            detect_secrets: g.detect_secrets,
                            detect_pii: g.detect_pii,
                            detect_prompt_injection: g.detect_prompt_injection,
                            blocked_terms: g.blocked_terms.clone(),
                        });
                        if engine.is_enabled() {
                            let idx = model_guardrails.len() as u16;
                            model_guardrails.push(Arc::new(engine));
                            Some(idx)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(NO_MODEL_GUARDRAIL);

                mappings.push(ModelMappingSpec {
                    model: model_cfg.model_name.clone(),
                    model_id: m_global_idx as u8,
                    upstream_idx: local_idx,
                    guardrail_idx,
                    quota_idx: model_quota_idx_by_model[m_global_idx],
                });
            }

            let models = AiModelTable::build(&mappings, listener_upstreams.len());
            let max_body_bytes = l_ai
                .max_body_bytes
                .unwrap_or(velda_ai::DEFAULT_MAX_BODY_BYTES)
                .clamp(1024, velda_ai::MAX_BODY_BYTES_CAP);
            let idle_timeout =
                Duration::from_millis(l_ai.idle_timeout_ms.unwrap_or(60_000).max(1_000));

            let guardrail = l_ai.guardrail.as_ref().and_then(|g| {
                if !g.enabled {
                    return None;
                }
                let engine = AiGuardrailEngine::build(&AiGuardrailSpec {
                    enabled: g.enabled,
                    action: GuardrailAction::from_str_opt(&g.action)
                        .unwrap_or(GuardrailAction::Block),
                    scan_output: g.scan_output,
                    detect_secrets: g.detect_secrets,
                    detect_pii: g.detect_pii,
                    detect_prompt_injection: g.detect_prompt_injection,
                    blocked_terms: g.blocked_terms.clone(),
                });
                if engine.is_enabled() {
                    Some(Arc::new(engine))
                } else {
                    None
                }
            });

            let cache = if let Some(ref c) = l_ai.cache
                && c.enabled
            {
                let (embedding_upstream, embedding_model, store) = if c.semantic_enabled {
                    let emb_uid = c.embedding_upstream_id.as_deref().unwrap_or("");
                    let Some(&global_idx) = upstream_by_id.get(emb_uid) else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI listener '{}' semantic cache references unknown embedding_upstream_id '{}'",
                                l.id, emb_uid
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
                    let vetp_id = c
                        .vector_etp_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(etp_id_trimmed);
                    let Some(etp_inst) = etp_registry.entries.get(vetp_id).cloned() else {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "AI listener '{}' semantic cache references unknown vector_etp_id '{}'",
                                l.id, vetp_id
                            ),
                        });
                    };
                    let cache_store = Arc::new(
                        AiCacheStore::new(etp_inst)
                            .map_err(|detail| EdgeError::InvalidConfig { detail })?,
                    );
                    (
                        Some(emb_up),
                        c.embedding_model
                            .as_deref()
                            .unwrap_or("")
                            .trim()
                            .to_string()
                            .into_boxed_str(),
                        Some(cache_store),
                    )
                } else {
                    (None, String::new().into_boxed_str(), None)
                };

                let write_queue = store.as_ref().map(|s| {
                    let q = Arc::new(AiCacheWriteQueue::new(num_lanes));
                    cache_writers.push((
                        Arc::clone(s),
                        Arc::clone(&q),
                        c.max_l2_candidates
                            .clamp(8, velda_ai::cache::CACHE_MAX_L2_CANDIDATES),
                        c.ttl_secs.clamp(1, velda_ai::cache::CACHE_MAX_TTL_SECS),
                    ));
                    q
                });

                let reuse_key = AiCacheReuseKey {
                    l1_max_bytes: c.l1_max_bytes,
                    ttl_secs: c.ttl_secs,
                    semantic_enabled: c.semantic_enabled,
                    similarity_threshold_bits: c.similarity_threshold.to_bits(),
                    max_l2_candidates: c.max_l2_candidates,
                    charge_quota_on_hit: c.charge_quota_on_hit,
                    embedding_upstream_id: c
                        .embedding_upstream_id
                        .as_deref()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                        .into_boxed_str(),
                    embedding_model: embedding_model.clone(),
                };
                let prompt_cache = prev_cache_eligible
                    .and_then(|p| p.listeners.get(&l.listener_id()))
                    .and_then(|pl| pl.cache.as_ref())
                    .filter(|pc| pc.reuse_key == reuse_key)
                    .map(|pc| Arc::clone(&pc.cache))
                    .unwrap_or_else(|| {
                        Arc::new(AiPromptCache::new(&AiCacheSpec {
                            enabled: true,
                            l1_max_bytes: c.l1_max_bytes,
                            ttl_secs: c.ttl_secs,
                            semantic_enabled: c.semantic_enabled,
                            similarity_threshold: c.similarity_threshold,
                            max_l2_candidates: c.max_l2_candidates,
                            charge_quota_on_hit: c.charge_quota_on_hit,
                        }))
                    });

                Some(Arc::new(AiCacheRuntime {
                    cache: prompt_cache,
                    embedding_upstream,
                    embedding_model,
                    store,
                    write_queue,
                    reuse_key,
                }))
            } else {
                None
            };

            listeners.insert(
                l.listener_id(),
                Arc::new(AiListenerRuntime {
                    listener_id: l.id.clone().into_boxed_str(),
                    quota_etp_id: etp_id_trimmed.to_string().into_boxed_str(),
                    models,
                    upstreams: listener_upstreams.into_boxed_slice(),
                    ledger,
                    model_ledger,
                    max_body_bytes,
                    idle_timeout,
                    guardrail,
                    model_guardrails: model_guardrails.into_boxed_slice(),
                    cache,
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
            all_upstreams,
            bg_alive,
        })
    }

    #[inline(always)]
    pub fn listener(&self, listener_hash: u32) -> Option<&Arc<AiListenerRuntime>> {
        self.listeners.get(&listener_hash)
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

#[allow(clippy::too_many_arguments)]
async fn sync_ledger_once(
    keys: &AiKeyTable,
    model_keys: &[Box<str>],
    store: &AiQuotaStore,
    ledger: &AiQuotaLedger,
    model_ledger: &AiQuotaLedger,
    force_all: bool,
    allow_idle_ping: bool,
    batch: &mut Vec<SyncBatchItem>,
    model_batch: &mut Vec<SyncBatchItem>,
    used_out: &mut Vec<i64>,
) {
    let now_unix = velda_core::clock::coarse_sec();
    ledger.collect_sync_batch(now_unix, force_all, batch);
    model_ledger.collect_sync_batch(now_unix, force_all, model_batch);
    if batch.is_empty() && model_batch.is_empty() {
        if allow_idle_ping {
            let ok = store.ping().await.is_ok();
            ledger.mark_ping_result(ok);
            model_ledger.mark_ping_result(ok);
        }
        return;
    }

    if !batch.is_empty() {
        let entries = keys.entries();
        let mut hex_ids: Vec<[u8; 32]> = vec![[0u8; 32]; batch.len()];
        for (i, item) in batch.iter().enumerate() {
            let _ = format_key_hash_id(&entries[item.key_idx as usize].key_hash, &mut hex_ids[i]);
        }
        let ops: Vec<QuotaSyncOp<'_>> = batch
            .iter()
            .enumerate()
            .map(|(i, item)| {
                // SAFETY: `format_key_hash_id` wrote 32 valid ASCII lowercase hex bytes.
                let key_id = unsafe { std::str::from_utf8_unchecked(&hex_ids[i]) };
                QuotaSyncOp {
                    key_id,
                    window: item.kind,
                    bucket_id: item.bucket_id,
                    delta: item.delta,
                    set_expire: item.set_expire,
                }
            })
            .collect();

        match store.sync_batch(&ops, used_out).await {
            Ok(()) if used_out.len() == batch.len() => {
                for (item, &used) in batch.iter().zip(used_out.iter()) {
                    ledger.apply_sync_result(*item, used);
                }
            }
            _ => {
                ledger.mark_sync_failure(batch);
            }
        }
    }

    if !model_batch.is_empty() {
        let ops: Vec<QuotaSyncOp<'_>> = model_batch
            .iter()
            .map(|item| QuotaSyncOp {
                key_id: &model_keys[item.key_idx as usize],
                window: item.kind,
                bucket_id: item.bucket_id,
                delta: item.delta,
                set_expire: item.set_expire,
            })
            .collect();

        match store.sync_batch(&ops, used_out).await {
            Ok(()) if used_out.len() == model_batch.len() => {
                for (item, &used) in model_batch.iter().zip(used_out.iter()) {
                    model_ledger.apply_sync_result(*item, used);
                }
            }
            _ => {
                model_ledger.mark_sync_failure(model_batch);
            }
        }
    }
}

async fn run_quota_ledger_sync_loop(
    alive: Arc<AtomicBool>,
    keys: Arc<AiKeyTable>,
    model_keys: Arc<Box<[Box<str>]>>,
    store: Arc<AiQuotaStore>,
    ledger: Arc<AiQuotaLedger>,
    model_ledger: Arc<AiQuotaLedger>,
) {
    let mut batch = Vec::with_capacity(keys.len() * 2);
    let mut model_batch = Vec::with_capacity(model_keys.len() * 2);
    let mut used_out = Vec::with_capacity((keys.len() + model_keys.len()) * 2);

    sync_ledger_once(
        &keys,
        &model_keys,
        &store,
        &ledger,
        &model_ledger,
        true,
        false,
        &mut batch,
        &mut model_batch,
        &mut used_out,
    )
    .await;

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
        sync_ledger_once(
            &keys,
            &model_keys,
            &store,
            &ledger,
            &model_ledger,
            force_all,
            allow_idle_ping,
            &mut batch,
            &mut model_batch,
            &mut used_out,
        )
        .await;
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
