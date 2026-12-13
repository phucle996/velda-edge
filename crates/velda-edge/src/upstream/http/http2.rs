use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use velda_connection_pool::{MultiplexedPool, PoolableResource};
use velda_core::StreamingMode;
use velda_http2::client::connection::Http2Client;
use velda_http2::strategy::Http2PipeStrategy;
use velda_rdma::{RdmaConfig, RdmaConnector};
use velda_tls::TlsClientEngine;

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;

#[derive(Clone, Debug)]
pub struct Http2ClientResource {
    pub client: Http2Client,
    pub endpoint: (u128, u16),
}

impl Http2ClientResource {
    pub fn new(client: Http2Client, endpoint: (u128, u16)) -> Self {
        Self { client, endpoint }
    }
}

impl PoolableResource for Http2ClientResource {
    fn is_healthy(&self) -> bool {
        self.client.is_healthy()
    }

    fn close(&mut self) {}
}

pub struct Http2Upstream {
    inner: EdgeUpstream,
    tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    rdma: Option<RdmaConfig>,
    pub streaming: StreamingMode,
    pub strategy: Http2PipeStrategy,
    pool: Arc<MultiplexedPool<(u128, u16), Http2ClientResource>>,
    pub max_connections_per_key: usize,
    pub max_concurrent_streams: u32,
    pub config: velda_http2::config::Http2Config,
    connect_lock: tokio::sync::Mutex<()>,
    last_probe_sec: AtomicU64,
}

impl std::fmt::Debug for Http2Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http2Upstream")
            .field("id", &self.inner.id())
            .field("rdma", &self.rdma.is_some())
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("max_connections_per_key", &self.max_connections_per_key)
            .field("max_concurrent_streams", &self.max_concurrent_streams)
            .finish()
    }
}

impl Http2Upstream {
    pub fn new(
        inner: EdgeUpstream,
        tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
        rdma: Option<RdmaConfig>,
        streaming: StreamingMode,
        shard_count: usize,
        max_connections_per_key: usize,
        max_concurrent_streams: u32,
    ) -> Self {
        let strategy = Http2PipeStrategy::from_streaming(streaming);
        Self {
            inner,
            tls,
            rdma,
            streaming,
            strategy,
            pool: Arc::new(
                MultiplexedPool::with_shards_and_owner(
                    shard_count,
                    velda_core::memory::register_global_owner("conn_pool:http2"),
                )
                .with_max_connections_per_key(max_connections_per_key),
            ),
            max_connections_per_key: max_connections_per_key.max(1),
            max_concurrent_streams,
            config: velda_http2::config::Http2Config::auto(),
            connect_lock: tokio::sync::Mutex::new(()),
            last_probe_sec: AtomicU64::new(0),
        }
    }

    async fn connect_client(
        &self,
        endpoint: (u128, u16),
        config: &velda_http2::config::Http2Config,
        connect_timeout: std::time::Duration,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Http2Client, String> {
        if let Some(ref rdma_cfg) = self.rdma {
            let stream = RdmaConnector::connect_stream(endpoint.0, endpoint.1, rdma_cfg)
                .await
                .map_err(|e| e.to_string())?;
            return velda_http2::client::connector::handshake_stream(
                stream,
                config,
                Some(connect_timeout),
                driver_runtime,
            )
            .await
            .map_err(|e| e.to_string());
        }
        let tls = self
            .tls
            .as_ref()
            .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
        velda_http2::client::connector::connect(
            endpoint.0,
            endpoint.1,
            tls,
            config,
            Some(connect_timeout),
            driver_runtime,
        )
        .await
        .map_err(|e| e.to_string())
    }

    #[inline]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    #[inline]
    pub fn request_timeout(&self) -> std::time::Duration {
        self.inner
            .timeouts()
            .request
            .unwrap_or(std::time::Duration::from_secs(60))
    }

    #[inline]
    pub fn is_tls(&self) -> bool {
        self.tls.is_some()
    }

    #[inline]
    pub fn target_host(&self) -> &str {
        if let Some((_, ref sni)) = self.tls {
            sni.as_ref()
        } else {
            self.inner.id()
        }
    }

    pub async fn acquire(
        &self,
        config: &velda_http2::config::Http2Config,
    ) -> Result<
        (
            Http2Client,
            velda_connection_pool::StreamLease<Http2ClientResource>,
        ),
        EdgeError,
    > {
        let max_streams = self.max_concurrent_streams;
        let connect_timeout = self.inner.timeouts().connect;
        let safe_idle_ms = self.inner.safe_idle_ms();

        let (client_and_lease, _endpoint) = self
            .inner
            .execute(|endpoint| async move {
                if let Some(lease) = self.pool.acquire_stream_ms(&endpoint, safe_idle_ms) {
                    if lease.client.is_healthy() {
                        let client = lease.client.clone();
                        return Ok::<_, String>(((client, lease), endpoint));
                    }
                    lease.mark_goaway();
                }

                let _guard = self.connect_lock.lock().await;

                if let Some(lease) = self.pool.acquire_stream_ms(&endpoint, safe_idle_ms) {
                    if lease.client.is_healthy() {
                        let client = lease.client.clone();
                        return Ok::<_, String>(((client, lease), endpoint));
                    }
                    lease.mark_goaway();
                }

                let fresh = self
                    .connect_client(endpoint, config, connect_timeout, None)
                    .await?;

                let res = Http2ClientResource::new(fresh.clone(), endpoint);
                let lease = self.pool.register(endpoint, res, max_streams);

                Ok::<_, String>(((fresh, lease), endpoint))
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(client_and_lease)
    }

    pub async fn acquire_fresh(
        &self,
        config: &velda_http2::config::Http2Config,
    ) -> Result<
        (
            Http2Client,
            velda_connection_pool::StreamLease<Http2ClientResource>,
        ),
        EdgeError,
    > {
        let max_streams = self.max_concurrent_streams;
        let connect_timeout = self.inner.timeouts().connect;

        let (client_and_lease, _endpoint) = self
            .inner
            .execute(|endpoint| async move {
                let fresh = self
                    .connect_client(endpoint, config, connect_timeout, None)
                    .await?;

                let res = Http2ClientResource::new(fresh.clone(), endpoint);
                let lease = self.pool.register(endpoint, res, max_streams);

                Ok::<_, String>(((fresh, lease), endpoint))
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(client_and_lease)
    }

    #[inline]
    pub fn connection_count_for_lane(&self, endpoint: &(u128, u16), lane: usize) -> usize {
        self.pool.connection_count_for_lane(endpoint, lane)
    }

    pub async fn prewarm_lane(
        &self,
        lane: usize,
        config: &velda_http2::config::Http2Config,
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

            let existing = self.pool.connection_count_for_lane(&addr, lane);
            let min_warm = 1;
            let to_establish = if existing < min_warm {
                min_warm - existing
            } else if existing < self.max_connections_per_key
                && !self
                    .pool
                    .has_headroom_for_lane(&addr, lane, self.max_concurrent_streams)
            {
                1
            } else {
                0
            };

            for _ in 0..to_establish {
                let connect_timeout = self.inner.timeouts().connect;

                match self
                    .connect_client(addr, config, connect_timeout, driver_runtime)
                    .await
                {
                    Ok(fresh) => {
                        if fresh.is_healthy() {
                            let res = Http2ClientResource::new(fresh, addr);
                            self.pool.register_warmed_to_lane(
                                addr,
                                lane,
                                res,
                                self.max_concurrent_streams,
                            );
                            tracing::debug!(endpoint = ?addr, lane, "Shadow Worker pre-warmed HTTP/2 connection");
                        }
                    }
                    Err(e) => {
                        tracing::debug!(endpoint = ?addr, lane, error = %e, "Shadow Worker pre-warm connect failed for HTTP/2");
                        break;
                    }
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
                if let Some(ref rdma_cfg) = self.rdma {
                    RdmaConnector::connect_stream(addr.0, addr.1, rdma_cfg)
                        .await
                        .is_ok()
                } else {
                    match velda_sock::connect::connect_tcp_u128(addr.0, addr.1, timeout).await {
                        Ok(stream) => {
                            let _ = stream
                                .into_std()
                                .and_then(|s| s.shutdown(std::net::Shutdown::Both));
                            true
                        }
                        _ => false,
                    }
                }
            } else {
                let safe_idle_ms = self.inner.safe_idle_ms();
                let leased = self.pool.acquire_stream_ms(&addr, safe_idle_ms);

                let (client, lease_opt) = match leased {
                    Some(lease) if lease.client.is_healthy() => (lease.client.clone(), Some(lease)),
                    Some(lease) => {
                        lease.mark_goaway();
                        health.record_active_result(&addr, false);
                        continue;
                    }
                    None => match self.connect_client(addr, &self.config, timeout, None).await {
                        Ok(fresh) => (fresh, None),
                        Err(_) => {
                            health.record_active_result(&addr, false);
                            continue;
                        }
                    },
                };

                let path = active_cfg.path.as_deref().unwrap_or("/healthz");
                let host = self.target_host();
                let uri: http::Uri = match format!("http://{}{}", host, path).parse() {
                    Ok(u) => u,
                    Err(_) => {
                        health.record_active_result(&addr, false);
                        continue;
                    }
                };
                let mut probe_ws = velda_core::memory::header::HeaderWorkspace::empty(4);
                probe_ws.insert(
                    http::header::USER_AGENT,
                    http::HeaderValue::from_static("Velda-HealthCheck"),
                );
                if let Ok(hv) = http::HeaderValue::from_str(host) {
                    probe_ws.insert(http::header::HOST, hv);
                }

                let send_res = client
                    .send_request(http::Method::GET, uri, probe_ws, true)
                    .await;
                let Ok((response_fut, _)) = send_res else {
                    if let Some(lease) = lease_opt {
                        lease.mark_goaway();
                    }
                    health.record_active_result(&addr, false);
                    continue;
                };

                match tokio::time::timeout(timeout, response_fut).await {
                    Ok(Ok(resp)) => {
                        let status = resp.status.as_u16();
                        let is_healthy = active_cfg.expected_statuses.is_empty()
                            || active_cfg.expected_statuses.contains(&status);
                        if is_healthy {
                            if lease_opt.is_none() {
                                self.pool.register_warmed_to_lane(
                                    addr,
                                    lane,
                                    Http2ClientResource::new(client, addr),
                                    self.max_concurrent_streams,
                                );
                            }
                            true
                        } else {
                            if let Some(lease) = lease_opt {
                                lease.mark_goaway();
                            }
                            false
                        }
                    }
                    _ => {
                        if let Some(lease) = lease_opt {
                            lease.mark_goaway();
                        }
                        false
                    }
                }
            };
            health.record_active_result(&addr, success);
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self.pool.evict_idle_lane(lane, self.inner.timeouts().idle);
    }
}
