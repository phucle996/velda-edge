use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::Duration;

use velda_ai::error::OpenAiErrorKind;
use velda_ai::router::{LlmUpstreamPool, LlmUpstreamSpec};
use velda_connection_pool::{MultiplexedPool, PoolConfig, PoolManager, StreamLease};
use velda_http2::client::connection::Http2Client;
use velda_http2::config::Http2Config;
use velda_rdma::{RdmaConfig, RdmaConnector};
use velda_tls::TlsClientEngine;

use crate::upstream::http::{Http1ClientResource, Http2ClientResource, UpstreamHttp1Stream};

const DEFAULT_AI_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_AI_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_AI_SAFE_IDLE_MS: u64 = 55_000;
const DEFAULT_AI_MIN_IDLE_PER_LANE: usize = 1;
const DEFAULT_AI_H2_MAX_CONNS_PER_KEY: usize = 4;
const DEFAULT_AI_H2_MAX_STREAMS: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AiTransportKind {
    Http1 = 0,
    Http2 = 1,
    Rdma = 2,
}

pub struct AiUpstreamConfig {
    pub pool_spec: LlmUpstreamSpec,
    pub transport: AiTransportKind,
    pub tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    pub rdma: Option<RdmaConfig>,
    pub host_header: Box<str>,
    pub base_path: Box<str>,
    pub ttft_timeout: Duration,
    pub provider_api_key: Option<Vec<u8>>,
    pub shard_count: usize,
}

enum AiPool {
    Http1(Arc<PoolManager<(u128, u16), Http1ClientResource>>),
    Http2 {
        pool: Arc<MultiplexedPool<(u128, u16), Http2ClientResource>>,
        config: Http2Config,
        connect_lock: tokio::sync::Mutex<()>,
    },
}

#[repr(C, align(64))]
pub struct AiUpstream {
    raw_endpoints: Box<[(u128, u16)]>,
    pub host_header: Box<str>,
    pub base_path: Box<str>,
    safe_idle_ms: u64,
    pub transport: AiTransportKind,
    pub is_tls: bool,
    pub selector: LlmUpstreamPool,
    pool: AiPool,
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
    assert!(std::mem::offset_of!(AiUpstream, is_tls) < 64);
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
            .field("transport", &self.transport)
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
        let fresh = self.upstream.connect_http1_stream(self.endpoint).await?;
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
            && let AiPool::Http1(ref pool) = self.upstream.pool
        {
            let res = Http1ClientResource {
                stream,
                created_at_ms: self.created_at_ms,
                last_used_at_ms: velda_core::clock::coarse_millis(),
            };
            pool.release(&self.endpoint, res, true, false);
        } else {
            self.stream = None;
        }
        self.upstream.selector.release_endpoint(self.ep_idx);
    }
}

pub struct AiH2Lease<'a> {
    pub client: Http2Client,
    lease: Option<StreamLease<Http2ClientResource>>,
    upstream: &'a AiUpstream,
    pub endpoint: (u128, u16),
    pub ep_idx: usize,
    pub is_reused: bool,
}

impl<'a> AiH2Lease<'a> {
    #[inline(always)]
    pub fn mark_goaway(&mut self) {
        if let Some(ref l) = self.lease {
            l.mark_goaway();
        }
    }

    #[inline(always)]
    pub fn mark_endpoint_unhealthy(&mut self) {
        self.mark_goaway();
        if let Some(slot) = self.upstream.selector.endpoints.get(self.ep_idx) {
            slot.set_healthy(false);
        }
    }

    pub async fn reconnect_fresh(&mut self) -> Result<(), OpenAiErrorKind> {
        self.mark_goaway();
        self.lease = None;
        let AiPool::Http2 {
            ref pool,
            ref config,
            ..
        } = self.upstream.pool
        else {
            return Err(OpenAiErrorKind::UpstreamBadGateway);
        };
        let fresh = self
            .upstream
            .connect_http2_client(self.endpoint, config, None)
            .await?;
        let res = Http2ClientResource::new(fresh.clone(), self.endpoint);
        let lease = pool.register(self.endpoint, res, DEFAULT_AI_H2_MAX_STREAMS);
        self.client = fresh;
        self.lease = Some(lease);
        self.is_reused = false;
        Ok(())
    }
}

impl Drop for AiH2Lease<'_> {
    fn drop(&mut self) {
        self.lease = None;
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
        let shards = cfg.shard_count.max(1);
        let pool = match cfg.transport {
            AiTransportKind::Http2 => AiPool::Http2 {
                pool: Arc::new(
                    MultiplexedPool::with_shards_and_owner(
                        shards,
                        velda_core::memory::register_global_owner("conn_pool:ai_h2"),
                    )
                    .with_max_connections_per_key(DEFAULT_AI_H2_MAX_CONNS_PER_KEY),
                ),
                config: Http2Config::auto(),
                connect_lock: tokio::sync::Mutex::new(()),
            },
            AiTransportKind::Http1 | AiTransportKind::Rdma => {
                let pool_cfg = PoolConfig {
                    max_idle_per_key: 32,
                    idle_timeout: DEFAULT_AI_IDLE_TIMEOUT,
                    max_lifetime: Some(Duration::from_secs(300)),
                    ..PoolConfig::default()
                };
                AiPool::Http1(Arc::new(PoolManager::with_config_shards_and_owner(
                    pool_cfg,
                    shards,
                    velda_core::memory::register_global_owner("conn_pool:ai"),
                )))
            }
        };
        let is_tls = cfg.tls.is_some();
        Self {
            raw_endpoints: raw_endpoints.into_boxed_slice(),
            host_header: cfg.host_header,
            base_path: cfg.base_path,
            safe_idle_ms: DEFAULT_AI_SAFE_IDLE_MS,
            transport: cfg.transport,
            is_tls,
            selector,
            pool,
            ttft_timeout: cfg.ttft_timeout,
            provider_api_key: cfg.provider_api_key,
            id,
            connect_timeout: DEFAULT_AI_CONNECT_TIMEOUT,
            idle_timeout: DEFAULT_AI_IDLE_TIMEOUT,
            tls: cfg.tls,
            rdma: cfg.rdma,
        }
    }

    #[inline(always)]
    pub fn is_http2(&self) -> bool {
        self.transport == AiTransportKind::Http2
    }

    #[inline(always)]
    pub fn provider_api_key(&self) -> Option<&[u8]> {
        self.provider_api_key.as_deref()
    }

    async fn connect_http1_stream(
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

    async fn connect_http2_client(
        &self,
        endpoint: (u128, u16),
        config: &Http2Config,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Http2Client, OpenAiErrorKind> {
        let tls = self
            .tls
            .as_ref()
            .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
        velda_http2::client::connector::connect(
            endpoint.0,
            endpoint.1,
            tls,
            config,
            Some(self.connect_timeout),
            driver_runtime,
        )
        .await
        .map_err(|e| match e {
            velda_http2::outcome::Http2Outcome::Io(io)
                if io.kind() == std::io::ErrorKind::TimedOut =>
            {
                OpenAiErrorKind::UpstreamTimeout
            }
            _ => OpenAiErrorKind::UpstreamBadGateway,
        })
    }

    pub async fn acquire(&self, prefix_hash: u64) -> Result<AiLease<'_>, OpenAiErrorKind> {
        let AiPool::Http1(ref pool) = self.pool else {
            return Err(OpenAiErrorKind::UpstreamBadGateway);
        };
        let ep_idx = self.selector.select_endpoint(prefix_hash)?;
        let endpoint = self.raw_endpoints[ep_idx];

        if let Some(res) = pool.acquire_with_safe_idle_ms(&endpoint, self.safe_idle_ms, None) {
            return Ok(AiLease {
                endpoint,
                stream: Some(res.stream),
                upstream: self,
                ep_idx,
                created_at_ms: res.created_at_ms,
                is_reused: true,
                reusable: true,
            });
        }

        match self.connect_http1_stream(endpoint).await {
            Ok(stream) => Ok(AiLease {
                endpoint,
                stream: Some(stream),
                upstream: self,
                ep_idx,
                created_at_ms: velda_core::clock::coarse_millis(),
                is_reused: false,
                reusable: true,
            }),
            Err(err) => {
                self.selector.endpoints[ep_idx].set_healthy(false);
                self.selector.release_endpoint(ep_idx);
                Err(err)
            }
        }
    }

    pub async fn acquire_http2(&self, prefix_hash: u64) -> Result<AiH2Lease<'_>, OpenAiErrorKind> {
        let AiPool::Http2 {
            ref pool,
            ref config,
            ref connect_lock,
        } = self.pool
        else {
            return Err(OpenAiErrorKind::UpstreamBadGateway);
        };
        let ep_idx = self.selector.select_endpoint(prefix_hash)?;
        let endpoint = self.raw_endpoints[ep_idx];

        if let Some(lease) = pool.acquire_stream_ms(&endpoint, self.safe_idle_ms) {
            if lease.client.is_healthy() {
                let client = lease.client.clone();
                return Ok(AiH2Lease {
                    client,
                    lease: Some(lease),
                    upstream: self,
                    endpoint,
                    ep_idx,
                    is_reused: true,
                });
            }
            lease.mark_goaway();
        }

        let _guard = connect_lock.lock().await;
        if let Some(lease) = pool.acquire_stream_ms(&endpoint, self.safe_idle_ms) {
            if lease.client.is_healthy() {
                let client = lease.client.clone();
                return Ok(AiH2Lease {
                    client,
                    lease: Some(lease),
                    upstream: self,
                    endpoint,
                    ep_idx,
                    is_reused: true,
                });
            }
            lease.mark_goaway();
        }

        match self.connect_http2_client(endpoint, config, None).await {
            Ok(fresh) => {
                let res = Http2ClientResource::new(fresh.clone(), endpoint);
                let lease = pool.register(endpoint, res, DEFAULT_AI_H2_MAX_STREAMS);
                Ok(AiH2Lease {
                    client: fresh,
                    lease: Some(lease),
                    upstream: self,
                    endpoint,
                    ep_idx,
                    is_reused: false,
                })
            }
            Err(err) => {
                self.selector.endpoints[ep_idx].set_healthy(false);
                self.selector.release_endpoint(ep_idx);
                Err(err)
            }
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        match self.pool {
            AiPool::Http1(ref pool) => {
                let _ = pool.evict_expired_lane(lane, self.idle_timeout);
                let _ = pool.prune_empty_lane(lane, Duration::from_secs(60));
            }
            AiPool::Http2 { ref pool, .. } => {
                let _ = pool.evict_idle_lane(lane, self.idle_timeout);
            }
        }
    }

    pub async fn prewarm_lane(&self, lane: usize, driver_runtime: Option<&tokio::runtime::Handle>) {
        match self.pool {
            AiPool::Http1(ref pool) => {
                for (idx, slot) in self.selector.endpoints.iter().enumerate() {
                    if !slot.is_healthy() {
                        continue;
                    }
                    let addr = self.raw_endpoints[idx];
                    let idle = pool.idle_conns_for_lane(&addr, lane);
                    if idle >= DEFAULT_AI_MIN_IDLE_PER_LANE {
                        continue;
                    }
                    for _ in 0..(DEFAULT_AI_MIN_IDLE_PER_LANE - idle) {
                        match self.connect_http1_stream(addr).await {
                            Ok(stream) => {
                                let now_ms = velda_core::clock::coarse_millis();
                                let res = Http1ClientResource {
                                    stream,
                                    created_at_ms: now_ms,
                                    last_used_at_ms: now_ms,
                                };
                                pool.release_to_lane(&addr, lane, res);
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            AiPool::Http2 {
                ref pool,
                ref config,
                ..
            } => {
                for (idx, slot) in self.selector.endpoints.iter().enumerate() {
                    if !slot.is_healthy() {
                        continue;
                    }
                    let addr = self.raw_endpoints[idx];
                    let existing = pool.connection_count_for_lane(&addr, lane);
                    let to_establish = if existing < DEFAULT_AI_MIN_IDLE_PER_LANE {
                        DEFAULT_AI_MIN_IDLE_PER_LANE - existing
                    } else if existing < DEFAULT_AI_H2_MAX_CONNS_PER_KEY
                        && !pool.has_headroom_for_lane(&addr, lane, DEFAULT_AI_H2_MAX_STREAMS)
                    {
                        1
                    } else {
                        0
                    };
                    for _ in 0..to_establish {
                        match self
                            .connect_http2_client(addr, config, driver_runtime)
                            .await
                        {
                            Ok(fresh) if fresh.is_healthy() => {
                                let res = Http2ClientResource::new(fresh, addr);
                                pool.register_warmed_to_lane(
                                    addr,
                                    lane,
                                    res,
                                    DEFAULT_AI_H2_MAX_STREAMS,
                                );
                            }
                            _ => break,
                        }
                    }
                }
            }
        }
    }
}
