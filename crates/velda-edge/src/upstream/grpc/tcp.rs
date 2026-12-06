use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use velda_connection_pool::{MultiplexedPool, PoolableResource};
use velda_core::StreamingMode;
use velda_grpc::config::GrpcConfig;
use velda_grpc::tcp::client::connector::GrpcUpstreamConnector;
use velda_grpc::tcp::strategy::GrpcPipeStrategy;
use velda_tls::TlsClientEngine;

use super::super::lb::EdgeUpstream;
use crate::error::EdgeError;

#[derive(Clone)]
pub struct GrpcTcpClientResource {
    pub client: GrpcUpstreamConnector,
}

impl PoolableResource for GrpcTcpClientResource {
    fn is_healthy(&self) -> bool {
        self.client.is_healthy()
    }

    fn close(&mut self) {}
}

impl std::fmt::Debug for GrpcTcpClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcTcpClientResource").finish()
    }
}

pub struct GrpcTcpUpstream {
    inner: EdgeUpstream,
    tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    pub streaming: StreamingMode,
    pub strategy: GrpcPipeStrategy,
    pool: Arc<MultiplexedPool<(u128, u16), GrpcTcpClientResource>>,
    pub max_concurrent_streams: u32,
    last_probe_sec: AtomicU64,
}

impl std::fmt::Debug for GrpcTcpUpstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcTcpUpstream")
            .field("id", &self.inner.id())
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("max_concurrent_streams", &self.max_concurrent_streams)
            .finish()
    }
}

impl GrpcTcpUpstream {
    pub fn new(
        inner: EdgeUpstream,
        tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
        streaming: StreamingMode,
        shard_count: usize,
        max_concurrent_streams: u32,
    ) -> Self {
        let strategy = GrpcPipeStrategy::from_streaming(streaming);
        Self {
            inner,
            tls,
            streaming,
            strategy,
            pool: Arc::new(MultiplexedPool::with_shards_and_owner(
                shard_count,
                velda_core::memory::register_global_owner("conn_pool:grpc_tcp"),
            )),
            max_concurrent_streams,
            last_probe_sec: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    pub async fn acquire(&self, config: &GrpcConfig) -> Result<GrpcUpstreamConnector, EdgeError> {
        let max_streams = self.max_concurrent_streams;
        let connect_timeout = self.inner.timeouts().connect;
        let safe_idle_ms = self.inner.safe_idle_ms();
        let tls = self
            .tls
            .as_ref()
            .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));

        let (connector, _endpoint) = self
            .inner
            .execute(|endpoint| async move {
                if let Some(lease) = self.pool.acquire_stream_ms(&endpoint, safe_idle_ms) {
                    let mut connector = lease.client.clone().with_target(endpoint.0, endpoint.1);
                    match connector.ready().await {
                        Ok(()) => return Ok::<_, String>((connector, endpoint)),
                        Err(_) => {
                            lease.mark_goaway();
                        }
                    }
                }

                let mut fresh = GrpcUpstreamConnector::connect(
                    endpoint.0,
                    endpoint.1,
                    tls,
                    config,
                    Some(connect_timeout),
                    None,
                )
                .await
                .map_err(|e| e.to_string())?
                .with_target(endpoint.0, endpoint.1);

                fresh
                    .ready()
                    .await
                    .map_err(|err| format!("Reconnected gRPC TCP client not ready: {err}"))?;

                let _ = self.pool.register(
                    endpoint,
                    GrpcTcpClientResource {
                        client: fresh.clone(),
                    },
                    max_streams,
                );

                Ok::<_, String>((fresh, endpoint))
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(connector)
    }

    pub async fn acquire_fresh(
        &self,
        config: &GrpcConfig,
    ) -> Result<GrpcUpstreamConnector, EdgeError> {
        let max_streams = self.max_concurrent_streams;
        let connect_timeout = self.inner.timeouts().connect;
        let tls = self
            .tls
            .as_ref()
            .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));

        let (connector, _endpoint) = self
            .inner
            .execute(|endpoint| async move {
                let mut fresh = GrpcUpstreamConnector::connect(
                    endpoint.0,
                    endpoint.1,
                    tls,
                    config,
                    Some(connect_timeout),
                    None,
                )
                .await
                .map_err(|e| e.to_string())?
                .with_target(endpoint.0, endpoint.1);

                fresh
                    .ready()
                    .await
                    .map_err(|err| format!("Fresh gRPC TCP client not ready: {err}"))?;

                let _ = self.pool.register(
                    endpoint,
                    GrpcTcpClientResource {
                        client: fresh.clone(),
                    },
                    max_streams,
                );

                Ok::<_, String>((fresh, endpoint))
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(connector)
    }

    pub async fn prewarm_lane(
        &self,
        lane: usize,
        config: &GrpcConfig,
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
            let tls = self
                .tls
                .as_ref()
                .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
            let connect_timeout = self.inner.timeouts().connect;

            match GrpcUpstreamConnector::connect(
                addr.0,
                addr.1,
                tls,
                config,
                Some(connect_timeout),
                driver_runtime,
            )
            .await
            {
                Ok(mut fresh) => {
                    let ready_res = tokio::time::timeout(connect_timeout, fresh.ready()).await;
                    if let Ok(Ok(_)) = ready_res {
                        let res = GrpcTcpClientResource { client: fresh };
                        self.pool.register_warmed_to_lane(
                            addr,
                            lane,
                            res,
                            self.max_concurrent_streams,
                        );
                        tracing::debug!(endpoint = ?addr, lane, "Shadow Worker pre-warmed gRPC TCP connection");
                    }
                }
                Err(e) => {
                    tracing::debug!(endpoint = ?addr, lane, error = %e, "Shadow Worker pre-warm connect failed for gRPC TCP");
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

        for ep in all_eps {
            let addr = (ep.ip, ep.port_be);
            let success = if active_cfg.check_type.eq_ignore_ascii_case("tcp") {
                match velda_sock::connect::connect_tcp_u128(addr.0, addr.1, timeout).await {
                    Ok(stream) => {
                        let _ = stream
                            .into_std()
                            .and_then(|s| s.shutdown(std::net::Shutdown::Both));
                        true
                    }
                    _ => false,
                }
            } else {
                let safe_idle_ms = self.inner.safe_idle_ms();
                let leased = self.pool.acquire_stream_ms(&addr, safe_idle_ms);

                if let Some(lease) = leased {
                    let mut client = lease.client.clone();
                    let ready_res = tokio::time::timeout(timeout, client.ready()).await;
                    if let Ok(Ok(_)) = ready_res {
                        health.record_active_result(&addr, true);
                        continue;
                    }
                    lease.mark_goaway();
                }

                let tls = self
                    .tls
                    .as_ref()
                    .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
                let config = GrpcConfig::default();

                match GrpcUpstreamConnector::connect(
                    addr.0,
                    addr.1,
                    tls,
                    &config,
                    Some(timeout),
                    None,
                )
                .await
                {
                    Ok(mut fresh) => {
                        let ready_res = tokio::time::timeout(timeout, fresh.ready()).await;
                        if let Ok(Ok(_)) = ready_res {
                            let res = GrpcTcpClientResource { client: fresh };
                            self.pool.register_warmed_to_lane(
                                addr,
                                lane,
                                res,
                                self.max_concurrent_streams,
                            );
                            true
                        } else {
                            false
                        }
                    }
                    Err(_) => false,
                }
            };
            health.record_active_result(&addr, success);
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self.pool.evict_idle_lane(lane, self.inner.timeouts().idle);
    }
}
