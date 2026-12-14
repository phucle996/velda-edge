use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Duration;

use velda_ai::error::OpenAiErrorKind;
use velda_ai::router::{LlmUpstreamPool, LlmUpstreamSpec};
use velda_connection_pool::{PoolConfig, PoolManager};
use velda_rdma::{RdmaConfig, RdmaConnector};
use velda_tls::TlsClientEngine;

use crate::upstream::http::{Http1ClientResource, UpstreamHttp1Stream};

const DEFAULT_AI_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_AI_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_AI_SAFE_IDLE_MS: u64 = 55_000;
const DEFAULT_AI_MIN_IDLE_PER_LANE: usize = 1;

pub struct AiUpstreamConfig {
    pub pool_spec: LlmUpstreamSpec,
    pub tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    pub rdma: Option<RdmaConfig>,
    pub host_header: Box<str>,
    pub base_path: Box<str>,
    pub ttft_timeout: Duration,
    pub provider_api_key: Option<Vec<u8>>,
    pub shard_count: usize,
}

#[repr(C, align(64))]
pub struct AiUpstream {
    raw_endpoints: Box<[(u128, u16)]>,
    pool: Arc<PoolManager<(u128, u16), Http1ClientResource>>,
    safe_idle_ms: u64,
    pub host_header: Box<str>,
    pub base_path: Box<str>,
    pub selector: LlmUpstreamPool,
    pub ttft_timeout: Duration,
    provider_api_key: Option<Vec<u8>>,
    pub id: Box<str>,
    connect_timeout: Duration,
    idle_timeout: Duration,
    tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    rdma: Option<RdmaConfig>,
}

const _: () = {
    assert!(std::mem::align_of::<AiUpstream>() == 64);
    assert!(std::mem::offset_of!(AiUpstream, selector) == 64);
};

impl Drop for AiUpstream {
    fn drop(&mut self) {
        if let Some(ref mut key) = self.provider_api_key {
            velda_seal::wipe_bytes(key);
        }
    }
}

impl std::fmt::Debug for AiUpstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiUpstream")
            .field("id", &self.id)
            .field("endpoints", &self.selector.endpoints.len())
            .field("tls", &self.tls.is_some())
            .field("rdma", &self.rdma.is_some())
            .field("has_provider_api_key", &self.provider_api_key.is_some())
            .finish()
    }
}

#[repr(C)]
pub struct AiLease<'a> {
    pub endpoint: (u128, u16),
    stream: Option<UpstreamHttp1Stream>,
    upstream: &'a AiUpstream,
    pub ep_idx: usize,
    created_at_ms: u64,
    pub is_reused: bool,
    reusable: bool,
}

impl<'a> AiLease<'a> {
    #[inline(always)]
    pub fn mark_closed(&mut self) {
        self.reusable = false;
    }

    #[inline(always)]
    pub fn mark_endpoint_unhealthy(&mut self) {
        self.reusable = false;
        if let Some(slot) = self.upstream.selector.endpoints.get(self.ep_idx) {
            slot.set_healthy(false);
        }
    }

    pub async fn reconnect_fresh(&mut self) -> Result<(), OpenAiErrorKind> {
        self.stream = None;
        self.reusable = false;
        let fresh = self.upstream.connect_stream(self.endpoint).await?;
        self.stream = Some(fresh);
        self.is_reused = false;
        self.created_at_ms = velda_core::clock::coarse_millis();
        self.reusable = true;
        Ok(())
    }
}

impl Deref for AiLease<'_> {
    type Target = UpstreamHttp1Stream;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.stream
            .as_ref()
            .expect("AI lease stream must be active")
    }
}

impl DerefMut for AiLease<'_> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.stream
            .as_mut()
            .expect("AI lease stream must be active")
    }
}

impl Drop for AiLease<'_> {
    fn drop(&mut self) {
        if self.reusable
            && let Some(stream) = self.stream.take()
        {
            let res = Http1ClientResource {
                stream,
                created_at_ms: self.created_at_ms,
                last_used_at_ms: velda_core::clock::coarse_millis(),
            };
            self.upstream.pool.release(&self.endpoint, res, true, false);
        } else {
            self.stream = None;
        }
        self.upstream.selector.release_endpoint(self.ep_idx);
    }
}

impl AiUpstream {
    pub fn new(cfg: AiUpstreamConfig) -> Self {
        let id = cfg.pool_spec.id.clone().into_boxed_str();
        let selector = LlmUpstreamPool::build(&cfg.pool_spec);
        let raw_endpoints: Vec<(u128, u16)> = selector
            .endpoints
            .iter()
            .map(|slot| velda_sock::socket_addr_to_raw(slot.addr))
            .collect();
        let pool_cfg = PoolConfig {
            max_idle_per_key: 32,
            idle_timeout: DEFAULT_AI_IDLE_TIMEOUT,
            max_lifetime: Some(Duration::from_secs(300)),
            ..PoolConfig::default()
        };
        let pool = Arc::new(PoolManager::with_config_shards_and_owner(
            pool_cfg,
            cfg.shard_count.max(1),
            velda_core::memory::register_global_owner("conn_pool:ai"),
        ));
        Self {
            id,
            selector,
            raw_endpoints: raw_endpoints.into_boxed_slice(),
            pool,
            tls: cfg.tls,
            rdma: cfg.rdma,
            host_header: cfg.host_header,
            base_path: cfg.base_path,
            ttft_timeout: cfg.ttft_timeout,
            connect_timeout: DEFAULT_AI_CONNECT_TIMEOUT,
            idle_timeout: DEFAULT_AI_IDLE_TIMEOUT,
            safe_idle_ms: DEFAULT_AI_SAFE_IDLE_MS,
            provider_api_key: cfg.provider_api_key,
        }
    }

    #[inline(always)]
    pub fn provider_api_key(&self) -> Option<&[u8]> {
        self.provider_api_key.as_deref()
    }

    async fn connect_stream(
        &self,
        endpoint: (u128, u16),
    ) -> Result<UpstreamHttp1Stream, OpenAiErrorKind> {
        if let Some(ref rdma_cfg) = self.rdma {
            let stream = RdmaConnector::connect_stream(endpoint.0, endpoint.1, rdma_cfg)
                .await
                .map_err(|_| OpenAiErrorKind::UpstreamBadGateway)?;
            return Ok(UpstreamHttp1Stream::Rdma(Box::new(stream)));
        }
        let tls = self
            .tls
            .as_ref()
            .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
        let stream = velda_http1::client::connector::connect(
            endpoint.0,
            endpoint.1,
            tls,
            Some(self.connect_timeout),
        )
        .await
        .map_err(|e| match e {
            velda_http1::Http1Outcome::Timeout => OpenAiErrorKind::UpstreamTimeout,
            velda_http1::Http1Outcome::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => {
                OpenAiErrorKind::UpstreamTimeout
            }
            _ => OpenAiErrorKind::UpstreamBadGateway,
        })?;
        Ok(UpstreamHttp1Stream::Tcp(stream))
    }

    pub async fn acquire(&self, prefix_hash: u64) -> Result<AiLease<'_>, OpenAiErrorKind> {
        let ep_idx = self.selector.select_endpoint(prefix_hash)?;
        let endpoint = self.raw_endpoints[ep_idx];

        if let Some(res) = self
            .pool
            .acquire_with_safe_idle_ms(&endpoint, self.safe_idle_ms, None)
        {
            return Ok(AiLease {
                stream: Some(res.stream),
                endpoint,
                ep_idx,
                is_reused: true,
                created_at_ms: res.created_at_ms,
                reusable: true,
                upstream: self,
            });
        }

        match self.connect_stream(endpoint).await {
            Ok(stream) => Ok(AiLease {
                stream: Some(stream),
                endpoint,
                ep_idx,
                is_reused: false,
                created_at_ms: velda_core::clock::coarse_millis(),
                reusable: true,
                upstream: self,
            }),
            Err(err) => {
                self.selector.endpoints[ep_idx].set_healthy(false);
                self.selector.release_endpoint(ep_idx);
                Err(err)
            }
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self.pool.evict_expired_lane(lane, self.idle_timeout);
        let _ = self.pool.prune_empty_lane(lane, Duration::from_secs(60));
    }

    pub async fn prewarm_lane(&self, lane: usize) {
        for (idx, slot) in self.selector.endpoints.iter().enumerate() {
            if !slot.is_healthy() {
                continue;
            }
            let addr = self.raw_endpoints[idx];
            let idle = self.pool.idle_conns_for_lane(&addr, lane);
            if idle >= DEFAULT_AI_MIN_IDLE_PER_LANE {
                continue;
            }
            for _ in 0..(DEFAULT_AI_MIN_IDLE_PER_LANE - idle) {
                match self.connect_stream(addr).await {
                    Ok(stream) => {
                        let now_ms = velda_core::clock::coarse_millis();
                        let res = Http1ClientResource {
                            stream,
                            created_at_ms: now_ms,
                            last_used_at_ms: now_ms,
                        };
                        self.pool.release_to_lane(&addr, lane, res);
                    }
                    Err(_) => break,
                }
            }
        }
    }
}
