use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustc_hash::FxHashMap;
use velda_ai::auth::{AiKeySpec, AiKeyTable};
use velda_ai::etp_store::{AiQuotaStore, QuotaSyncOp};
use velda_ai::quota::{AiQuotaLedger, SyncBatchItem};
use velda_ai::router::{
    AiListenerRouter, LlmEndpointSpec, LlmUpstreamPool, LlmUpstreamSpec, ModelMappingSpec,
};
use velda_etp::EtpRegistry;
use velda_sync::domain::ai::{AiGatewaySyncConfig, decode_hex_32};
use velda_sync::domain::listener::ListenerConfig;
use velda_tls::{ClientTlsConfig, TlsClientEngine};

use crate::error::EdgeError;

const QUOTA_COALESCE_MS: u64 = 5;
const QUOTA_RECONCILE_MS: u64 = 1_000;
const LLM_HEALTH_PROBE_SECS: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmTransport {
    Http1,
    Http2,
    Rdma,
}

pub struct LlmUpstreamMeta {
    pub id: Box<str>,
    pub transport: LlmTransport,
    pub tls_enabled: bool,
    pub tls_sni: Box<str>,
    pub tls_client: Option<TlsClientEngine>,
    pub host_header: Box<str>,
    pub base_path: Box<str>,
    pub ttft_timeout: Duration,
    provider_api_key: Option<Vec<u8>>,
}

impl LlmUpstreamMeta {
    #[inline(always)]
    pub fn provider_api_key(&self) -> Option<&[u8]> {
        self.provider_api_key.as_deref()
    }
}

impl Drop for LlmUpstreamMeta {
    fn drop(&mut self) {
        if let Some(ref mut key) = self.provider_api_key {
            velda_seal::wipe_bytes(key);
        }
    }
}

impl std::fmt::Debug for LlmUpstreamMeta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmUpstreamMeta")
            .field("id", &self.id)
            .field("transport", &self.transport)
            .field("tls_enabled", &self.tls_enabled)
            .field("has_provider_api_key", &self.provider_api_key.is_some())
            .finish()
    }
}

pub struct AiListenerRuntime {
    pub listener_id: Box<str>,
    pub quota_etp_id: Box<str>,
    pub router: AiListenerRouter,
    pub ledger: Arc<AiQuotaLedger>,
    pub upstream_meta: Box<[LlmUpstreamMeta]>,
    pub max_body_bytes: usize,
    pub idle_timeout: Duration,
}

impl std::fmt::Debug for AiListenerRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiListenerRuntime")
            .field("listener_id", &self.listener_id)
            .field("mappings_count", &self.router.mappings().len())
            .field("quota_etp_id", &self.quota_etp_id)
            .field("quota_lanes", &self.ledger.num_lanes())
            .finish()
    }
}

pub struct AiGatewayRuntime {
    pub keys: Arc<AiKeyTable>,
    pub listeners: FxHashMap<u32, Arc<AiListenerRuntime>>,
    bg_alive: Arc<AtomicBool>,
}

impl Default for AiGatewayRuntime {
    fn default() -> Self {
        Self {
            keys: Arc::new(AiKeyTable::build(&[])),
            listeners: FxHashMap::default(),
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

impl AiGatewayRuntime {
    pub fn build(
        listeners_cfg: &[ListenerConfig],
        ai_cfg: &AiGatewaySyncConfig,
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Self, EdgeError> {
        let mut key_specs = Vec::with_capacity(ai_cfg.ai_keys.len());
        for k in &ai_cfg.ai_keys {
            let Some(key_hash) = decode_hex_32(&k.key_hash_hex) else {
                return Err(EdgeError::InvalidConfig {
                    detail: format!("AI key '{}' has invalid key_hash_hex", k.id),
                });
            };
            key_specs.push(AiKeySpec {
                id: k.id.clone(),
                key_hash,
                enabled: k.enabled,
                expires_at_unix: k.expires_at_unix,
                allow_all_models: k.allow_all_models,
                allowed_models: k.allowed_models.clone(),
                tokens_5h_limit: k.tokens_5h_limit,
                tokens_7d_limit: k.tokens_7d_limit,
                max_inflight: k.max_inflight,
            });
        }
        let keys = Arc::new(AiKeyTable::build(&key_specs));
        let num_lanes = velda_core::hardware::global_hardware_topology()
            .available_cores
            .max(1);

        let upstream_by_id: HashMap<&str, usize> = ai_cfg
            .llm_upstreams
            .iter()
            .enumerate()
            .map(|(idx, u)| (u.id.as_str(), idx))
            .collect();

        let mut etp_groups: HashMap<String, (Arc<AiQuotaStore>, Arc<AiQuotaLedger>)> =
            HashMap::new();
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
            let ledger = if let Some((_, existing_ledger)) = etp_groups.get(etp_id_trimmed) {
                Arc::clone(existing_ledger)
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
                etp_groups.insert(etp_id_trimmed.to_string(), (store, Arc::clone(&ledger)));
                ledger
            };

            let mut local_upstream_map: HashMap<usize, u16> = HashMap::new();
            let mut pools: Vec<LlmUpstreamPool> = Vec::new();
            let mut metas: Vec<LlmUpstreamMeta> = Vec::new();
            let mut mappings: Vec<ModelMappingSpec> = Vec::with_capacity(l_ai.model_mappings.len());

            for m in &l_ai.model_mappings {
                let Some(&global_idx) = upstream_by_id.get(m.llm_upstream_id.as_str()) else {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "AI listener '{}' maps model '{}' to unknown llm_upstream '{}'",
                            l.id, m.model, m.llm_upstream_id
                        ),
                    });
                };
                let local_idx = if let Some(&existing) = local_upstream_map.get(&global_idx) {
                    existing
                } else {
                    let u = &ai_cfg.llm_upstreams[global_idx];
                    let mut ep_specs = Vec::with_capacity(u.endpoints.len());
                    for ep in &u.endpoints {
                        ep_specs.push(LlmEndpointSpec {
                            addr: resolve_endpoint_addr(&ep.address)?,
                            weight: ep.weight.max(1),
                        });
                    }
                    let pool = LlmUpstreamPool::build(&LlmUpstreamSpec {
                        id: u.id.clone(),
                        endpoints: ep_specs,
                        kv_cache_affinity: u.kv_cache_affinity,
                        max_inflight_per_endpoint: u.max_inflight_per_endpoint,
                        ttft_timeout_ms: u.ttft_timeout_ms,
                    });

                    let provider_api_key = match u.provider_api_key_sealed.as_deref() {
                        Some(v) if !v.trim().is_empty() => {
                            let mut plain = if velda_seal::is_sealed(v) {
                                let aad = velda_seal::aad_llm_upstream(&u.id);
                                keyring.unseal_string(v, aad.as_bytes()).map_err(|e| {
                                    EdgeError::InvalidConfig {
                                        detail: format!(
                                            "Failed to unseal llm_upstream '{}' provider_api_key: {e}",
                                            u.id
                                        ),
                                    }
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
                    let tls_client = if u.tls_enabled {
                        let engine = TlsClientEngine::new(&[ClientTlsConfig {
                            sni: vec![sni.clone()],
                            versions: vec!["1.3".into(), "1.2".into()],
                            alpn: vec!["http/1.1".into()],
                            ca_pem: None,
                            client_cert_pem: None,
                            client_key_pem: None,
                            insecure_skip_verify: u.tls_insecure_skip_verify,
                        }])
                        .map_err(EdgeError::Tls)?;
                        Some(engine)
                    } else {
                        None
                    };
                    let transport = match u.transport.as_str() {
                        "http2" => LlmTransport::Http2,
                        "rdma" => LlmTransport::Rdma,
                        _ => LlmTransport::Http1,
                    };

                    let idx_u16 = pools.len() as u16;
                    pools.push(pool);
                    metas.push(LlmUpstreamMeta {
                        id: u.id.clone().into_boxed_str(),
                        transport,
                        tls_enabled: u.tls_enabled,
                        tls_sni: sni.into_boxed_str(),
                        tls_client,
                        host_header: host_header.into_boxed_str(),
                        base_path: u
                            .base_path
                            .trim_end_matches('/')
                            .to_string()
                            .into_boxed_str(),
                        ttft_timeout: Duration::from_millis(u.ttft_timeout_ms.max(1_000)),
                        provider_api_key,
                    });
                    local_upstream_map.insert(global_idx, idx_u16);
                    idx_u16
                };

                mappings.push(ModelMappingSpec {
                    model: m.model.clone(),
                    upstream_idx: local_idx,
                });
            }

            let router = AiListenerRouter::build(&mappings, pools);
            let max_body_bytes = l_ai
                .max_body_bytes
                .unwrap_or(velda_ai::DEFAULT_MAX_BODY_BYTES)
                .clamp(1024, velda_ai::MAX_BODY_BYTES_CAP);
            let idle_timeout =
                Duration::from_millis(l_ai.idle_timeout_ms.unwrap_or(60_000).max(1_000));

            listeners.insert(
                l.listener_id(),
                Arc::new(AiListenerRuntime {
                    listener_id: l.id.clone().into_boxed_str(),
                    quota_etp_id: etp_id_trimmed.to_string().into_boxed_str(),
                    router,
                    ledger,
                    upstream_meta: metas.into_boxed_slice(),
                    max_body_bytes,
                    idle_timeout,
                }),
            );
        }

        let bg_alive = Arc::new(AtomicBool::new(!listeners.is_empty()));
        if !listeners.is_empty()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            for (_, (store, ledger)) in etp_groups {
                let bg_flag = Arc::clone(&bg_alive);
                let bg_keys = Arc::clone(&keys);
                handle.spawn(async move {
                    run_quota_ledger_sync_loop(bg_flag, bg_keys, store, ledger).await;
                });
            }

            let bg_flag = Arc::clone(&bg_alive);
            let bg_listeners: Vec<Arc<AiListenerRuntime>> = listeners.values().cloned().collect();
            handle.spawn(async move {
                run_llm_health_probe_loop(bg_flag, bg_listeners).await;
            });
        }

        Ok(Self {
            keys,
            listeners,
            bg_alive,
        })
    }

    #[inline(always)]
    pub fn listener(&self, listener_hash: u32) -> Option<&Arc<AiListenerRuntime>> {
        self.listeners.get(&listener_hash)
    }
}

#[inline(always)]
fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn sync_ledger_once(
    keys: &AiKeyTable,
    store: &AiQuotaStore,
    ledger: &AiQuotaLedger,
    force_all: bool,
    batch: &mut Vec<SyncBatchItem>,
    used_out: &mut Vec<i64>,
) {
    let now_unix = now_unix_secs();
    ledger.collect_sync_batch(now_unix, force_all, batch);
    if batch.is_empty() {
        return;
    }

    let entries = keys.entries();
    let ops: Vec<QuotaSyncOp<'_>> = batch
        .iter()
        .map(|item| QuotaSyncOp {
            key_id: &entries[item.key_idx as usize].id,
            window: item.kind,
            bucket_id: item.bucket_id,
            delta: item.delta,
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

async fn run_quota_ledger_sync_loop(
    alive: Arc<AtomicBool>,
    keys: Arc<AiKeyTable>,
    store: Arc<AiQuotaStore>,
    ledger: Arc<AiQuotaLedger>,
) {
    let mut batch = Vec::with_capacity(keys.len() * 2);
    let mut used_out = Vec::with_capacity(keys.len() * 2);

    sync_ledger_once(&keys, &store, &ledger, true, &mut batch, &mut used_out).await;

    let mut reconcile = tokio::time::interval(Duration::from_millis(QUOTA_RECONCILE_MS));
    reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    reconcile.tick().await;

    while alive.load(Ordering::Acquire) {
        let force_all = tokio::select! {
            _ = ledger.wait_sync_signal() => {
                tokio::time::sleep(Duration::from_millis(QUOTA_COALESCE_MS)).await;
                false
            }
            _ = reconcile.tick() => true,
        };
        if !alive.load(Ordering::Acquire) {
            break;
        }
        sync_ledger_once(&keys, &store, &ledger, force_all, &mut batch, &mut used_out).await;
    }
}

async fn run_llm_health_probe_loop(alive: Arc<AtomicBool>, listeners: Vec<Arc<AiListenerRuntime>>) {
    let mut interval = tokio::time::interval(Duration::from_secs(LLM_HEALTH_PROBE_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while alive.load(Ordering::Acquire) {
        interval.tick().await;
        if !alive.load(Ordering::Acquire) {
            break;
        }
        for listener in &listeners {
            for u_idx in 0..listener.upstream_meta.len() {
                let Some(pool) = listener.router.upstream(u_idx as u16) else {
                    continue;
                };
                for ep in pool.endpoints.iter() {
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
}
