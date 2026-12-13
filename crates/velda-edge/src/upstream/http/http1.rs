use std::cell::RefCell;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

use velda_connection_pool::{PoolConfig, PoolManager, PoolableResource};
use velda_core::StreamingMode;
use velda_http1::server::connection::{ensure_io_buf, recycle_io_buf};
use velda_http1::strategy::Http1PipeStrategy;
use velda_rdma::{RdmaConfig, RdmaConnector, RdmaStream};
use velda_tls::TlsClientEngine;

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;

pub enum UpstreamHttp1Stream {
    Tcp(velda_http1::client::connector::UpstreamHttp1Stream),
    Rdma(Box<RdmaStream>),
}

impl UpstreamHttp1Stream {
    pub fn is_healthy(&self) -> bool {
        match self {
            Self::Tcp(s) => s.is_healthy(),
            Self::Rdma(s) => s.is_healthy(),
        }
    }
}

impl std::fmt::Debug for UpstreamHttp1Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tcp(s) => f.debug_tuple("Tcp").field(s).finish(),
            Self::Rdma(_) => f.debug_tuple("Rdma").finish(),
        }
    }
}

impl AsyncRead for UpstreamHttp1Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            Self::Rdma(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for UpstreamHttp1Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            Self::Rdma(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write_vectored(cx, bufs),
            Self::Rdma(s) => Pin::new(s.as_mut()).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Tcp(s) => s.is_write_vectored(),
            Self::Rdma(s) => s.is_write_vectored(),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            Self::Rdma(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            Self::Rdma(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

thread_local! {
    static H1_IO_BUF_SCRATCH: RefCell<Vec<bytes::BytesMut>> = const { RefCell::new(Vec::new()) };
}

#[inline]
fn take_io_buf() -> bytes::BytesMut {
    H1_IO_BUF_SCRATCH
        .with(|pool| pool.borrow_mut().pop())
        .unwrap_or_default()
}

#[inline]
fn return_io_buf(mut buf: bytes::BytesMut) {
    buf.clear();
    recycle_io_buf(&mut buf, 16_384);
    if buf.capacity() == 0 {
        return;
    }
    let _ = H1_IO_BUF_SCRATCH.try_with(|pool| {
        let mut guard = pool.borrow_mut();
        if guard.len() < 16 {
            guard.push(buf);
        }
    });
}

#[derive(Debug)]
pub struct Http1ClientResource {
    pub stream: UpstreamHttp1Stream,
    pub created_at_ms: u64,
    pub last_used_at_ms: u64,
}

const _: () = assert!(
    std::mem::size_of::<Option<Http1ClientResource>>()
        * velda_connection_pool::MAX_CONNS_PER_BUCKET
        <= velda_core::memory::PAGE_SIZE
);

const RECENT_USAGE_HEALTHY_THRESHOLD_MS: u64 = 500;

impl PoolableResource for Http1ClientResource {
    #[inline]
    fn is_healthy(&self) -> bool {
        if velda_core::clock::coarse_millis().saturating_sub(self.last_used_at_ms)
            < RECENT_USAGE_HEALTHY_THRESHOLD_MS
        {
            return true;
        }
        self.stream.is_healthy()
    }

    fn close(&mut self) {}

    fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    fn last_used_at_ms(&self) -> u64 {
        self.last_used_at_ms
    }

    fn touch(&mut self) {
        self.last_used_at_ms = velda_core::clock::coarse_millis();
    }

    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_at_ms = now_ms;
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
    created_at_ms: u64,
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
        return_io_buf(std::mem::take(&mut self.read_buf));
        return_io_buf(std::mem::take(&mut self.write_buf));
        if !self.reusable {
            return;
        }
        if let Some(stream) = self.stream.take() {
            let res = Http1ClientResource {
                stream,
                created_at_ms: self.created_at_ms,
                last_used_at_ms: velda_core::clock::coarse_millis(),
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
    rdma: Option<RdmaConfig>,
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
            .field("rdma", &self.rdma.is_some())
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
        rdma: Option<RdmaConfig>,
        streaming: StreamingMode,
        pool_config: PoolConfig,
        shard_count: usize,
        buffer_config: Option<&velda_sync::domain::upstream::UpstreamBufferConfig>,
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
        let pool = Arc::new(PoolManager::with_config_shards_and_owner(
            pool_config,
            shard_count,
            velda_core::memory::register_global_owner("conn_pool:http1"),
        ));
        Self {
            inner,
            pool,
            tls,
            rdma,
            streaming,
            strategy,
            config,
            proxy_buffer_size,
            last_probe_sec: AtomicU64::new(0),
        }
    }

    async fn connect_stream(
        &self,
        endpoint: (u128, u16),
        connect_timeout: std::time::Duration,
    ) -> Result<UpstreamHttp1Stream, String> {
        if let Some(ref rdma_cfg) = self.rdma {
            let stream = RdmaConnector::connect_stream(endpoint.0, endpoint.1, rdma_cfg)
                .await
                .map_err(|e| e.to_string())?;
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
            Some(connect_timeout),
        )
        .await
        .map_err(|e| e.to_string())?;
        Ok(UpstreamHttp1Stream::Tcp(stream))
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
    pub fn request_timeout(&self) -> std::time::Duration {
        self.inner
            .timeouts()
            .request
            .unwrap_or(std::time::Duration::from_secs(60))
    }

    #[inline]
    pub fn try_acquire_pooled(&self) -> Option<Http1Lease<'_>> {
        let endpoint = self.inner.select_endpoint().ok()?;
        let res =
            self.pool
                .acquire_with_safe_idle_ms(&endpoint, self.inner.safe_idle_ms(), None)?;
        Some(Http1Lease {
            stream: Some(res.stream),
            read_buf: take_io_buf(),
            write_buf: take_io_buf(),
            endpoint,
            pool: &self.pool,
            reusable: true,
            is_reused: true,
            created_at_ms: res.created_at_ms,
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
            let connect_timeout = self.inner.timeouts().connect;
            let safe_idle_ms = self.inner.safe_idle_ms();
            let pool = &self.pool;

            let (stream, endpoint, created_at_ms, is_reused) = self
                .inner
                .execute(|endpoint| async move {
                    if let Some(res) = pool.acquire_with_safe_idle_ms(&endpoint, safe_idle_ms, None)
                    {
                        return Ok::<_, String>((res.stream, endpoint, res.created_at_ms, true));
                    }

                    tokio::task::yield_now().await;

                    if let Some(res) = pool.acquire_with_safe_idle_ms(&endpoint, safe_idle_ms, None)
                    {
                        return Ok::<_, String>((res.stream, endpoint, res.created_at_ms, true));
                    }

                    let stream = self.connect_stream(endpoint, connect_timeout).await?;

                    Ok::<_, String>((stream, endpoint, velda_core::clock::coarse_millis(), false))
                })
                .await
                .map_err(|e| EdgeError::Upstream(e.to_string()))?;

            Ok(Http1Lease {
                stream: Some(stream),
                read_buf: take_io_buf(),
                write_buf: take_io_buf(),
                endpoint,
                pool: &self.pool,
                reusable: true,
                is_reused,
                created_at_ms,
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
            let connect_timeout = self.inner.timeouts().connect;

            let (stream, endpoint) = self
                .inner
                .execute(|endpoint| async move {
                    let stream = self.connect_stream(endpoint, connect_timeout).await?;

                    Ok::<_, String>((stream, endpoint))
                })
                .await
                .map_err(|e| EdgeError::Upstream(e.to_string()))?;

            Ok(Http1Lease {
                stream: Some(stream),
                read_buf: take_io_buf(),
                write_buf: take_io_buf(),
                endpoint,
                pool: &self.pool,
                reusable: true,
                is_reused: false,
                created_at_ms: velda_core::clock::coarse_millis(),
                proxy_buffer_size: self.proxy_buffer_size,
            })
        })
    }

    #[inline]
    pub fn idle_conns_for_lane(&self, endpoint: &(u128, u16), lane: usize) -> usize {
        self.pool.idle_conns_for_lane(endpoint, lane)
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let idle_timeout = self.inner.timeouts().idle;
        let _ = self.pool.evict_expired_lane(lane, idle_timeout);
        let _ = self
            .pool
            .prune_empty_lane(lane, std::time::Duration::from_secs(60));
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
            if idle >= min_idle {
                continue;
            }
            for _ in 0..(min_idle - idle) {
                let connect_timeout = self.inner.timeouts().connect;

                match self.connect_stream(addr, connect_timeout).await {
                    Ok(stream) => {
                        let now_ms = velda_core::clock::coarse_millis();
                        let res = Http1ClientResource {
                            stream,
                            created_at_ms: now_ms,
                            last_used_at_ms: now_ms,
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
                let sampled =
                    self.pool
                        .acquire_random_from_lane_ms(&addr, lane, safe_idle_ms, seed);

                let (mut stream, was_reused) = match sampled {
                    Some(res) => (res.stream, true),
                    None => match self.connect_stream(addr, timeout).await {
                        Ok(s) => (s, false),
                        Err(_) => {
                            health.record_active_result(&addr, false);
                            continue;
                        }
                    },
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
                        let now_ms = velda_core::clock::coarse_millis();
                        let res = Http1ClientResource {
                            stream,
                            created_at_ms: now_ms,
                            last_used_at_ms: now_ms,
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
