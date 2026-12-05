use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use velda_connection_pool::{PoolConfig, PoolManager, PoolableResource};
use velda_core::StreamingMode;
pub use velda_http1::client::connector::UpstreamHttp1Stream;
use velda_http1::server::connection::{ensure_io_buf, recycle_io_buf};
use velda_http1::strategy::Http1PipeStrategy;
use velda_tls::TlsClientEngine;

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;

#[derive(Debug)]
pub struct Http1ClientResource {
    pub stream: UpstreamHttp1Stream,
    pub read_buf: bytes::BytesMut,
    pub write_buf: bytes::BytesMut,
    pub created_at: Instant,
    pub last_used_at: Instant,
    pub last_used_coarse_ms: u64,
}

const RECENT_USAGE_HEALTHY_THRESHOLD_MS: u64 = 500;

impl PoolableResource for Http1ClientResource {
    #[inline]
    fn is_healthy(&self) -> bool {
        if velda_core::clock::coarse_millis().saturating_sub(self.last_used_coarse_ms)
            < RECENT_USAGE_HEALTHY_THRESHOLD_MS
        {
            return true;
        }
        self.stream.is_healthy()
    }

    fn close(&mut self) {}

    fn created_at(&self) -> Instant {
        self.created_at
    }

    fn last_used_at(&self) -> Instant {
        self.last_used_at
    }

    fn touch(&mut self) {
        self.last_used_at = velda_core::clock::coarse_instant();
        self.last_used_coarse_ms = velda_core::clock::coarse_millis();
    }

    fn touch_at(&mut self, now: Instant) {
        self.last_used_at = now;
        self.last_used_coarse_ms = velda_core::clock::coarse_millis();
    }

    fn on_cold_store(&mut self) {
        self.stream.detach_for_cold();
    }

    fn on_hot_restore(&mut self) {
        self.stream.attach_for_hot();
    }
}

pub struct Http1Lease<'a> {
    stream: Option<UpstreamHttp1Stream>,
    pub read_buf: bytes::BytesMut,
    pub write_buf: bytes::BytesMut,
    pub endpoint: (u128, u16),
    pool: &'a PoolManager<(u128, u16), Http1ClientResource>,
    reusable: bool,
    pub is_reused: bool,
    created_at: Instant,
    pub proxy_buffer_size: usize,
}

impl<'a> Http1Lease<'a> {
    #[inline]
    pub fn mark_closed(&mut self) {
        self.reusable = false;
    }

    #[inline]
    pub fn split_read(&mut self) -> (&mut UpstreamHttp1Stream, &mut bytes::BytesMut) {
        ensure_io_buf(&mut self.read_buf, 4096);
        (
            self.stream.as_mut().expect("stream must be active"),
            &mut self.read_buf,
        )
    }

    #[inline]
    pub fn split_write(&mut self) -> (&mut UpstreamHttp1Stream, &mut bytes::BytesMut) {
        ensure_io_buf(&mut self.write_buf, 4096);
        (
            self.stream.as_mut().expect("stream must be active"),
            &mut self.write_buf,
        )
    }

    #[inline]
    pub fn split_all(
        &mut self,
    ) -> (
        &mut UpstreamHttp1Stream,
        &mut bytes::BytesMut,
        &mut bytes::BytesMut,
    ) {
        ensure_io_buf(&mut self.read_buf, 4096);
        ensure_io_buf(&mut self.write_buf, 4096);
        (
            self.stream.as_mut().expect("stream must be active"),
            &mut self.read_buf,
            &mut self.write_buf,
        )
    }
}

impl Deref for Http1Lease<'_> {
    type Target = UpstreamHttp1Stream;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.stream.as_ref().expect("stream must be active")
    }
}

impl DerefMut for Http1Lease<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.stream.as_mut().expect("stream must be active")
    }
}

impl Drop for Http1Lease<'_> {
    fn drop(&mut self) {
        if !self.reusable {
            self.read_buf.clear();
            self.write_buf.clear();
            recycle_io_buf(&mut self.read_buf, 16_384);
            recycle_io_buf(&mut self.write_buf, 16_384);
            return;
        }
        if let Some(stream) = self.stream.take() {
            let mut read_buf = std::mem::take(&mut self.read_buf);
            let mut write_buf = std::mem::take(&mut self.write_buf);
            read_buf.clear();
            recycle_io_buf(&mut read_buf, 16_384);
            write_buf.clear();
            recycle_io_buf(&mut write_buf, 16_384);
            let res = Http1ClientResource {
                stream,
                read_buf,
                write_buf,
                created_at: self.created_at,
                last_used_at: velda_core::clock::coarse_instant(),
                last_used_coarse_ms: velda_core::clock::coarse_millis(),
            };
            self.pool.release(&self.endpoint, res, true, false);
        }
    }
}

pub struct LeaseGuard<'a>(Option<Http1Lease<'a>>);

impl<'a> LeaseGuard<'a> {
    #[inline]
    pub fn new(lease: Http1Lease<'a>) -> Self {
        Self(Some(lease))
    }

    #[inline]
    pub fn is_reused(&self) -> bool {
        self.0.as_ref().expect("lease must be active").is_reused
    }

    #[inline]
    pub fn replace(&mut self, fresh: Http1Lease<'a>) {
        if let Some(mut old) = self.0.take() {
            old.mark_closed();
        }
        self.0 = Some(fresh);
    }

    #[inline]
    pub fn commit(mut self) -> Http1Lease<'a> {
        self.0.take().expect("lease must be active")
    }
}

impl<'a> Deref for LeaseGuard<'a> {
    type Target = UpstreamHttp1Stream;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("lease must be active").deref()
    }
}

impl<'a> DerefMut for LeaseGuard<'a> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_mut().expect("lease must be active").deref_mut()
    }
}

impl Drop for LeaseGuard<'_> {
    fn drop(&mut self) {
        if let Some(mut lease) = self.0.take() {
            lease.mark_closed();
        }
    }
}

pub struct Http1Upstream {
    inner: EdgeUpstream,
    pool: Arc<PoolManager<(u128, u16), Http1ClientResource>>,
    tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
    pub streaming: StreamingMode,
    pub strategy: Http1PipeStrategy,
    pub config: velda_http1::config::Http1Config,
    pub proxy_buffer_size: usize,
    last_probe_sec: AtomicU64,
}

impl std::fmt::Debug for Http1Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http1Upstream")
            .field("id", &self.inner.id())
            .field("tls_sni", &self.tls.as_ref().map(|(_, sni)| sni))
            .field("streaming", &self.streaming)
            .field("strategy", &self.strategy)
            .field("proxy_buffer_size", &self.proxy_buffer_size)
            .finish()
    }
}

impl Http1Upstream {
    pub fn new(
        inner: EdgeUpstream,
        tls: Option<(Arc<TlsClientEngine>, Arc<str>)>,
        streaming: StreamingMode,
        pool_config: PoolConfig,
        shard_count: usize,
        buffer_config: Option<&velda_sync::post_sync::upstream::UpstreamBufferConfig>,
    ) -> Self {
        let strategy = if let Some(buf) = buffer_config
            && let Some(buffering) = buf.proxy_buffering
        {
            if buffering {
                Http1PipeStrategy::Buffered
            } else {
                Http1PipeStrategy::from_streaming(streaming)
            }
        } else {
            Http1PipeStrategy::from_streaming(streaming)
        };
        let mut config = velda_http1::config::Http1Config::auto();
        let mut proxy_buffer_size = 32768;
        if let Some(buf) = buffer_config {
            if let Some(pbs) = buf.proxy_buffer_size {
                proxy_buffer_size = pbs;
                config.initial_buffer_capacity = pbs;
            }
            if let Some(cbbs) = buf.client_body_buffer_size {
                config.client_body_buffer_size = cbbs;
            }
            if let Some(mbs) = buf.max_body_size {
                config.max_body_size = mbs;
            }
        }
        let pool = Arc::new(PoolManager::with_config_and_shards(
            pool_config,
            shard_count,
        ));
        Self {
            inner,
            pool,
            tls,
            streaming,
            strategy,
            config,
            proxy_buffer_size,
            last_probe_sec: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    #[inline]
    pub fn is_healthy(&self, addr: &(u128, u16)) -> bool {
        self.inner.health().is_healthy(addr)
    }

    #[inline]
    pub fn record_success(&self, addr: &(u128, u16)) {
        self.inner.health().record_success(addr);
    }

    #[inline]
    pub fn record_failure(&self, addr: &(u128, u16)) {
        self.inner.health().record_failure(addr);
    }

    #[inline]
    pub fn request_timeout(&self) -> std::time::Duration {
        self.inner
            .timeouts()
            .request
            .unwrap_or(std::time::Duration::from_secs(60))
    }

    #[inline]
    pub fn try_acquire_pooled(&self) -> Option<Http1Lease<'_>> {
        let endpoint = self.inner.select_endpoint().ok()?;
        let res = self
            .pool
            .acquire_with_lifetime(&endpoint, self.inner.timeouts().idle, None)?;
        Some(Http1Lease {
            stream: Some(res.stream),
            read_buf: res.read_buf,
            write_buf: res.write_buf,
            endpoint,
            pool: &self.pool,
            reusable: true,
            is_reused: true,
            created_at: res.created_at,
            proxy_buffer_size: self.proxy_buffer_size,
        })
    }

    #[inline]
    pub async fn acquire(&self) -> Result<Http1Lease<'_>, EdgeError> {
        if let Some(lease) = self.try_acquire_pooled() {
            return Ok(lease);
        }
        self.acquire_cold().await
    }

    #[cold]
    #[inline(never)]
    fn acquire_cold(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<Http1Lease<'_>, EdgeError>> + Send + '_>> {
        Box::pin(async move {
            let tls = self
                .tls
                .as_ref()
                .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
            let connect_timeout = self.inner.timeouts().connect;
            let idle_timeout = self.inner.timeouts().idle;
            let pool = &self.pool;

            let (stream, read_buf, write_buf, endpoint, created_at, is_reused) = self
                .inner
                .execute(|endpoint| async move {
                    if let Some(res) = pool.acquire_with_lifetime(&endpoint, idle_timeout, None) {
                        return Ok::<_, String>((
                            res.stream,
                            res.read_buf,
                            res.write_buf,
                            endpoint,
                            res.created_at,
                            true,
                        ));
                    }

                    tokio::task::yield_now().await;

                    if let Some(res) = pool.acquire_with_lifetime(&endpoint, idle_timeout, None) {
                        return Ok::<_, String>((
                            res.stream,
                            res.read_buf,
                            res.write_buf,
                            endpoint,
                            res.created_at,
                            true,
                        ));
                    }

                    let stream = velda_http1::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        tls,
                        Some(connect_timeout),
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    Ok::<_, String>((
                        stream,
                        bytes::BytesMut::new(),
                        bytes::BytesMut::new(),
                        endpoint,
                        velda_core::clock::coarse_instant(),
                        false,
                    ))
                })
                .await
                .map_err(|e| EdgeError::Upstream(e.to_string()))?;

            Ok(Http1Lease {
                stream: Some(stream),
                read_buf,
                write_buf,
                endpoint,
                pool: &self.pool,
                reusable: true,
                is_reused,
                created_at,
                proxy_buffer_size: self.proxy_buffer_size,
            })
        })
    }

    #[inline]
    pub async fn acquire_fresh(&self) -> Result<Http1Lease<'_>, EdgeError> {
        self.acquire_fresh_cold().await
    }

    #[cold]
    #[inline(never)]
    fn acquire_fresh_cold(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<Http1Lease<'_>, EdgeError>> + Send + '_>> {
        Box::pin(async move {
            let tls = self
                .tls
                .as_ref()
                .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
            let connect_timeout = self.inner.timeouts().connect;

            let (stream, endpoint) = self
                .inner
                .execute(|endpoint| async move {
                    let stream = velda_http1::client::connector::connect(
                        endpoint.0,
                        endpoint.1,
                        tls,
                        Some(connect_timeout),
                    )
                    .await
                    .map_err(|e| e.to_string())?;

                    Ok::<_, String>((stream, endpoint))
                })
                .await
                .map_err(|e| EdgeError::Upstream(e.to_string()))?;

            Ok(Http1Lease {
                stream: Some(stream),
                read_buf: bytes::BytesMut::new(),
                write_buf: bytes::BytesMut::new(),
                endpoint,
                pool: &self.pool,
                reusable: true,
                is_reused: false,
                created_at: velda_core::clock::coarse_instant(),
                proxy_buffer_size: self.proxy_buffer_size,
            })
        })
    }

    #[inline]
    pub fn idle_conns_for_lane(&self, endpoint: &(u128, u16), lane: usize) -> usize {
        self.pool.idle_conns_for_lane(endpoint, lane)
    }

    pub async fn prewarm_lane(&self, lane: usize, min_idle: usize) {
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

            let idle = self.pool.idle_conns_for_lane(&addr, lane);
            if idle < min_idle {
                let needed = min_idle - idle;
                for _ in 0..needed {
                    let tls_ref = self
                        .tls
                        .as_ref()
                        .map(|(engine, sni)| (engine.as_ref(), sni.as_ref()));
                    let connect_timeout = self.inner.timeouts().connect;

                    match velda_http1::client::connector::connect(
                        addr.0,
                        addr.1,
                        tls_ref,
                        Some(connect_timeout),
                    )
                    .await
                    {
                        Ok(stream) => {
                            let res = Http1ClientResource {
                                stream,
                                read_buf: bytes::BytesMut::new(),
                                write_buf: bytes::BytesMut::new(),
                                created_at: velda_core::clock::coarse_instant(),
                                last_used_at: velda_core::clock::coarse_instant(),
                                last_used_coarse_ms: velda_core::clock::coarse_millis(),
                            };
                            self.pool.release_to_lane(&addr, lane, res);
                            tracing::debug!(endpoint = ?addr, lane, "Shadow Worker pre-warmed HTTP/1.1 connection");
                        }
                        Err(e) => {
                            tracing::debug!(endpoint = ?addr, lane, error = %e, "Shadow Worker pre-warm connect failed for HTTP/1.1");
                            break;
                        }
                    }
                }
            }
        }
    }

    pub async fn check_active_health(&self, lane: usize, seed: u32) {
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
                let idle_timeout = self.inner.timeouts().idle;
                let sampled = self
                    .pool
                    .acquire_random_from_lane(&addr, lane, idle_timeout, seed);

                let (mut stream, was_reused) = match sampled {
                    Some(res) => (res.stream, true),
                    None => {
                        let tls_ref = self.tls.as_ref().map(|(e, s)| (e.as_ref(), s.as_ref()));
                        match velda_http1::client::connector::connect(
                            addr.0,
                            addr.1,
                            tls_ref,
                            Some(timeout),
                        )
                        .await
                        {
                            Ok(s) => (s, false),
                            Err(_) => {
                                health.record_active_result(&addr, false);
                                continue;
                            }
                        }
                    }
                };

                let path = active_cfg.path.as_deref().unwrap_or("/healthz");
                let host = self
                    .tls
                    .as_ref()
                    .map(|(_, sni)| sni.as_ref())
                    .unwrap_or_else(|| self.inner.id());
                let probe_req = format!(
                    "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Velda-HealthCheck\r\nConnection: keep-alive\r\n\r\n"
                );

                let io_fut = async {
                    stream.write_all(probe_req.as_bytes()).await.ok()?;
                    let mut buf = [0u8; 64];
                    let n = stream.read(&mut buf).await.ok()?;
                    if n >= 12 && &buf[..8] == b"HTTP/1.1" {
                        let status = std::str::from_utf8(&buf[9..12]).ok()?.parse::<u16>().ok()?;
                        Some(status)
                    } else {
                        None
                    }
                };

                match tokio::time::timeout(timeout, io_fut).await {
                    Ok(Some(status))
                        if active_cfg.expected_statuses.is_empty()
                            || active_cfg.expected_statuses.contains(&status) =>
                    {
                        let res = Http1ClientResource {
                            stream,
                            read_buf: bytes::BytesMut::new(),
                            write_buf: bytes::BytesMut::new(),
                            created_at: velda_core::clock::coarse_instant(),
                            last_used_at: velda_core::clock::coarse_instant(),
                            last_used_coarse_ms: velda_core::clock::coarse_millis(),
                        };
                        self.pool.release_to_lane(&addr, lane, res);
                        true
                    }
                    _ => {
                        let _ = stream.shutdown().await;
                        if was_reused {
                            self.pool.drain_endpoint_from_lane(&addr, lane);
                        }
                        false
                    }
                }
            };
            health.record_active_result(&addr, success);
        }
    }
}
