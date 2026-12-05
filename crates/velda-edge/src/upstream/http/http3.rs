use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use velda_connection_pool::{MultiplexedPool, PoolableResource};
use velda_core::StreamingMode;
use velda_http3::client::connector::Http3Client;
use velda_http3::config::Http3Config;
use velda_http3::quinn_proto;
use velda_http3::strategy::Http3PipeStrategy;

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;

#[derive(Clone)]
pub struct Http3ClientResource {
    pub client: Http3Client,
}

impl PoolableResource for Http3ClientResource {
    fn is_healthy(&self) -> bool {
        !self.client.is_closed()
    }

    fn close(&mut self) {}
}

impl std::fmt::Debug for Http3ClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http3ClientResource")
            .field("target", &self.client.target())
            .field("is_closed", &self.client.is_closed())
            .finish()
    }
}

pub struct Http3Upstream {
    inner: EdgeUpstream,
    pub target_sni: Arc<str>,
    pub streaming: StreamingMode,
    pub strategy: Http3PipeStrategy,
    pool: Arc<MultiplexedPool<(u128, u16), Http3ClientResource>>,
    pub max_connections_per_key: usize,
    pub max_concurrent_streams: u32,
    connect_lock: tokio::sync::Mutex<()>,
    pub config: Http3Config,
    pub quic_config: Arc<quinn_proto::ClientConfig>,
    last_probe_sec: AtomicU64,
}

impl std::fmt::Debug for Http3Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http3Upstream")
            .field("id", &self.inner.id())
            .field("target_sni", &self.target_sni)
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("max_connections_per_key", &self.max_connections_per_key)
            .field("max_concurrent_streams", &self.max_concurrent_streams)
            .finish()
    }
}

impl Http3Upstream {
    pub fn new(
        inner: EdgeUpstream,
        target_sni: Arc<str>,
        streaming: StreamingMode,
        shard_count: usize,
        max_connections_per_key: usize,
        max_concurrent_streams: u32,
        quic_config: Arc<quinn_proto::ClientConfig>,
    ) -> Self {
        let strategy = Http3PipeStrategy::from_streaming(streaming);
        Self {
            inner,
            target_sni,
            streaming,
            strategy,
            pool: Arc::new(
                MultiplexedPool::with_shards(shard_count)
                    .with_max_connections_per_key(max_connections_per_key),
            ),
            max_connections_per_key: max_connections_per_key.max(1),
            max_concurrent_streams,
            connect_lock: tokio::sync::Mutex::new(()),
            config: Http3Config::auto(),
            quic_config,
            last_probe_sec: AtomicU64::new(0),
        }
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

    pub async fn acquire(
        &self,
        config: &Http3Config,
    ) -> Result<
        (
            Http3Client,
            velda_connection_pool::StreamLease<Http3ClientResource>,
        ),
        EdgeError,
    > {
        let max_streams = self.max_concurrent_streams;
        let sni = Arc::clone(&self.target_sni);
        let idle_timeout = self.inner.timeouts().idle;
        let quic_tls = Arc::clone(&self.quic_config);

        let ((client, lease), _endpoint) = self
            .inner
            .execute(|endpoint| {
                let sni = Arc::clone(&sni);
                let quic_tls = Arc::clone(&quic_tls);
                async move {
                    if let Some(lease) = self.pool.acquire_stream(&endpoint, idle_timeout) {
                        return Ok::<_, String>(((lease.client.clone(), lease), endpoint));
                    }

                    // 2. Slow-path: acquire connect lock to serialize fresh QUIC connection establishment
                    let _guard = self.connect_lock.lock().await;

                    if let Some(lease) = self.pool.acquire_stream(&endpoint, idle_timeout) {
                        return Ok::<_, String>(((lease.client.clone(), lease), endpoint));
                    }

                    let client = velda_http3::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        &sni,
                        config,
                        (*quic_tls).clone(),
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let res = Http3ClientResource {
                        client: client.clone(),
                    };
                    let lease = self.pool.register(endpoint, res, max_streams);

                    Ok::<_, String>(((client, lease), endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok((client, lease))
    }

    pub async fn acquire_fresh(
        &self,
        config: &Http3Config,
    ) -> Result<
        (
            Http3Client,
            velda_connection_pool::StreamLease<Http3ClientResource>,
        ),
        EdgeError,
    > {
        let max_streams = self.max_concurrent_streams;
        let sni = Arc::clone(&self.target_sni);
        let idle_timeout = self.inner.timeouts().idle;
        let quic_tls = Arc::clone(&self.quic_config);

        let ((client, lease), _endpoint) = self
            .inner
            .execute(|endpoint| {
                let sni = Arc::clone(&sni);
                let quic_tls = Arc::clone(&quic_tls);
                async move {
                    let _guard = self.connect_lock.lock().await;
                    if let Some(lease) = self.pool.acquire_stream(&endpoint, idle_timeout) {
                        return Ok::<_, String>(((lease.client.clone(), lease), endpoint));
                    }

                    let client = velda_http3::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        &sni,
                        config,
                        (*quic_tls).clone(),
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    let res = Http3ClientResource {
                        client: client.clone(),
                    };
                    let lease = self.pool.register(endpoint, res, max_streams);

                    Ok::<_, String>(((client, lease), endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok((client, lease))
    }

    pub async fn prewarm_lane(
        &self,
        lane: usize,
        config: &Http3Config,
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

            if !self
                .pool
                .has_headroom_for_lane(&addr, lane, self.max_concurrent_streams)
            {
                let sni = Arc::clone(&self.target_sni);
                let quic_tls = Arc::clone(&self.quic_config);

                match velda_http3::client::connector::connect(
                    addr.0,
                    addr.1,
                    &sni,
                    config,
                    (*quic_tls).clone(),
                    driver_runtime,
                )
                .await
                {
                    Ok(client) => {
                        let res = Http3ClientResource { client };
                        self.pool.register_warmed_to_lane(
                            addr,
                            lane,
                            res,
                            self.max_concurrent_streams,
                        );
                        tracing::debug!(endpoint = ?addr, lane, "Shadow Worker pre-warmed HTTP/3 connection");
                    }
                    Err(e) => {
                        tracing::debug!(endpoint = ?addr, lane, error = %e, "Shadow Worker pre-warm connect failed for HTTP/3");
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
        let idle_timeout = self.inner.timeouts().idle;

        for ep in all_eps {
            let addr = (ep.ip, ep.port_be);
            let leased = self.pool.acquire_stream(&addr, idle_timeout);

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
                match tokio::time::timeout(
                    timeout,
                    velda_http3::client::connector::connect(
                        addr.0,
                        addr.1,
                        &sni,
                        &self.config,
                        (*quic_tls).clone(),
                        None,
                    ),
                )
                .await
                {
                    Ok(Ok(client)) => {
                        let res = Http3ClientResource { client };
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
}
