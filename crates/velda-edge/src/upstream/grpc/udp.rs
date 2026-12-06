use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use velda_connection_pool::{MultiplexedPool, PoolableResource};
use velda_core::StreamingMode;
use velda_grpc::udp::client::connector::GrpcUdpClient;
use velda_grpc::udp::strategy::GrpcUdpPipeStrategy;

use super::super::lb::EdgeUpstream;
use crate::error::EdgeError;

#[derive(Clone)]
pub struct GrpcUdpClientResource {
    pub client: GrpcUdpClient,
}

impl GrpcUdpClientResource {
    pub fn new(client: GrpcUdpClient) -> Self {
        Self { client }
    }
}

impl std::fmt::Debug for GrpcUdpClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcUdpClientResource").finish()
    }
}

impl PoolableResource for GrpcUdpClientResource {
    fn is_healthy(&self) -> bool {
        !self.client.is_closed()
    }

    fn close(&mut self) {}
}

pub struct GrpcUdpUpstream {
    inner: EdgeUpstream,
    pub target_sni: Arc<str>,
    pub streaming: StreamingMode,
    pub strategy: GrpcUdpPipeStrategy,
    pool: Arc<MultiplexedPool<(u128, u16), GrpcUdpClientResource>>,
    pub max_concurrent_streams: u32,
    pub quic_config: Arc<velda_grpc::udp::quinn_proto::ClientConfig>,
    last_probe_sec: AtomicU64,
}

impl std::fmt::Debug for GrpcUdpUpstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcUdpUpstream")
            .field("id", &self.inner.id())
            .field("target_sni", &self.target_sni)
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("max_concurrent_streams", &self.max_concurrent_streams)
            .finish()
    }
}

impl GrpcUdpUpstream {
    pub fn new(
        inner: EdgeUpstream,
        target_sni: Arc<str>,
        streaming: StreamingMode,
        shard_count: usize,
        max_concurrent_streams: u32,
        quic_config: Arc<velda_grpc::udp::quinn_proto::ClientConfig>,
    ) -> Self {
        let strategy = GrpcUdpPipeStrategy::from_streaming(streaming);
        Self {
            inner,
            target_sni,
            streaming,
            strategy,
            pool: Arc::new(MultiplexedPool::with_shards_and_owner(
                shard_count,
                velda_core::memory::register_global_owner("conn_pool:grpc_udp"),
            )),
            max_concurrent_streams,
            quic_config,
            last_probe_sec: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    pub async fn acquire(
        &self,
        config: &velda_grpc::config::GrpcConfig,
    ) -> Result<GrpcUdpClient, EdgeError> {
        let max_streams = self.max_concurrent_streams;
        let server_name: &str = &self.target_sni;
        let safe_idle_ms = self.inner.safe_idle_ms();
        let quic_tls = Arc::clone(&self.quic_config);

        let (fresh, _endpoint) = self
            .inner
            .execute(|endpoint| {
                let quic_tls = Arc::clone(&quic_tls);
                async move {
                    if let Some(lease) = self.pool.acquire_stream_ms(&endpoint, safe_idle_ms) {
                        if !lease.client.is_closed() {
                            return Ok::<_, String>((lease.client.clone(), endpoint));
                        }
                        lease.mark_goaway();
                    }

                    let fresh = velda_grpc::udp::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        server_name,
                        config,
                        (*quic_tls).clone(),
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let _ = self.pool.register(
                        endpoint,
                        GrpcUdpClientResource::new(fresh.clone()),
                        max_streams,
                    );

                    Ok::<_, String>((fresh, endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(fresh)
    }

    pub async fn acquire_fresh(
        &self,
        config: &velda_grpc::config::GrpcConfig,
    ) -> Result<GrpcUdpClient, EdgeError> {
        let max_streams = self.max_concurrent_streams;
        let server_name: &str = &self.target_sni;
        let quic_tls = Arc::clone(&self.quic_config);

        let (fresh, _endpoint) = self
            .inner
            .execute(|endpoint| {
                let quic_tls = Arc::clone(&quic_tls);
                async move {
                    let fresh = velda_grpc::udp::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        server_name,
                        config,
                        (*quic_tls).clone(),
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let _ = self.pool.register(
                        endpoint,
                        GrpcUdpClientResource::new(fresh.clone()),
                        max_streams,
                    );

                    Ok::<_, String>((fresh, endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(fresh)
    }

    pub async fn prewarm_lane(
        &self,
        lane: usize,
        config: &velda_grpc::config::GrpcConfig,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) {
        let endpoints = self.inner.current_endpoints();
        let all_eps = endpoints.all_endpoints();
        if all_eps.is_empty() {
            return;
        }

        for ep in all_eps {
            let addr = (ep.ip, ep.port_be);
            if !self.inner.health().is_healthy(&addr) {
                continue;
            }

            if self
                .pool
                .has_headroom_for_lane(&addr, lane, self.max_concurrent_streams)
            {
                continue;
            }
            let sni = Arc::clone(&self.target_sni);
            let quic_tls = Arc::clone(&self.quic_config);

            match velda_grpc::udp::client::connector::connect(
                addr.0,
                addr.1,
                &sni,
                config,
                (*quic_tls).clone(),
                driver_runtime,
            )
            .await
            {
                Ok(fresh) => {
                    let res = GrpcUdpClientResource::new(fresh);
                    self.pool
                        .register_warmed_to_lane(addr, lane, res, self.max_concurrent_streams);
                    tracing::debug!(endpoint = ?addr, lane, "Shadow Worker pre-warmed gRPC UDP connection");
                }
                Err(e) => {
                    tracing::debug!(endpoint = ?addr, lane, error = %e, "Shadow Worker pre-warm connect failed for gRPC UDP");
                }
            }
        }
    }

    pub async fn check_active_health(&self, lane: usize, _seed: u32) {
        let health = self.inner.health();
        let active_cfg = match health.config().active.as_ref() {
            Some(a) if a.enabled => a,
            _ => return,
        };

        let now_sec = velda_core::clock::coarse_sec();
        let interval_sec = active_cfg.interval.as_secs().max(1);
        let last = self.last_probe_sec.load(Ordering::Relaxed);
        if now_sec < last + interval_sec {
            return;
        }
        self.last_probe_sec.store(now_sec, Ordering::Relaxed);

        let endpoints = self.inner.current_endpoints();
        let all_eps = endpoints.all_endpoints();
        if all_eps.is_empty() {
            return;
        }

        let timeout = active_cfg.timeout;
        let safe_idle_ms = self.inner.safe_idle_ms();

        for ep in all_eps {
            let addr = (ep.ip, ep.port_be);
            let leased = self.pool.acquire_stream_ms(&addr, safe_idle_ms);

            let success = if let Some(lease) = leased {
                if !lease.client.is_closed() {
                    true
                } else {
                    lease.mark_goaway();
                    false
                }
            } else {
                let sni = Arc::clone(&self.target_sni);
                let quic_tls = Arc::clone(&self.quic_config);
                let config = velda_grpc::config::GrpcConfig::default();

                match tokio::time::timeout(
                    timeout,
                    velda_grpc::udp::client::connector::connect(
                        addr.0,
                        addr.1,
                        &sni,
                        &config,
                        (*quic_tls).clone(),
                        None,
                    ),
                )
                .await
                {
                    Ok(Ok(client)) => {
                        let res = GrpcUdpClientResource::new(client);
                        self.pool.register_warmed_to_lane(
                            addr,
                            lane,
                            res,
                            self.max_concurrent_streams,
                        );
                        true
                    }
                    _ => false,
                }
            };
            health.record_active_result(&addr, success);
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self.pool.evict_idle_lane(lane, self.inner.timeouts().idle);
    }
}
