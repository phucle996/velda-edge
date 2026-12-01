//! Downstream HTTP/1.1 Connection Driver (RFC 9112).
//!
//! Architectural Perspective (Góc nhìn Ingress):
//! Manages active TCP/TLS downstream streams, coordinating request head parsing,
//! body extraction, keep-alive state transitions, buffer compaction, and response flushing.

use bytes::{Bytes, BytesMut};
use http::StatusCode;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use velda_core::{Body, HeaderWorkspace};

use super::request::{
    Http1BodyFraming, Http1ServerRequest, Http1ServerRequestHead, decode_body, decode_request,
    decode_request_head,
};
use super::response::{
    HeadEncodeOptions, Http1ServerResponse, Http1ServerResponseHead, send_chunked_head,
    send_head_coalesced, send_parts,
};
use crate::config::Http1Config;
use crate::outcome::Http1Outcome;

/// Non-blocking stream tee event emitted by [`Http1ServerConnection`] on mirror-enabled routes.
#[derive(Debug)]
pub enum Http1BodyTeeEvent {
    Data(Bytes),
    End,
}

/// Pushes one zero-copy payload chunk into an active HTTP/1.1 body tee channel.
#[inline(always)]
pub fn tee_chunk(tee: &mut Option<mpsc::Sender<Http1BodyTeeEvent>>, chunk: Bytes) {
    if chunk.is_empty() {
        return;
    }
    if let Some(tx) = tee.as_ref() {
        // Reserve 1 slot exclusively for `End` so terminal signaling never hits Full.
        if tx.capacity() <= 1 || tx.try_send(Http1BodyTeeEvent::Data(chunk)).is_err() {
            *tee = None;
        }
    }
}

/// Flushes clean EOF into an active HTTP/1.1 body tee channel and consumes it.
#[inline(always)]
pub fn tee_end(tee: &mut Option<mpsc::Sender<Http1BodyTeeEvent>>) {
    if let Some(tx) = tee.take() {
        let _ = tx.try_send(Http1BodyTeeEvent::End);
    }
}

const LOCAL_IO_BUF_POOL_MAX: usize = 64;

thread_local! {
    static LOCAL_IO_BUFS: std::cell::RefCell<Vec<BytesMut>> =
        std::cell::RefCell::new(Vec::with_capacity(LOCAL_IO_BUF_POOL_MAX));
}

/// Acquires a recycled [`BytesMut`] buffer of at least `min_cap` from the current worker's LIFO cache.
#[inline]
pub fn acquire_io_buf(min_cap: usize) -> BytesMut {
    let pooled = LOCAL_IO_BUFS.with(|pool| pool.borrow_mut().pop());
    match pooled {
        Some(mut buf) => {
            buf.clear();
            if buf.capacity() < min_cap {
                buf.reserve(min_cap);
            }
            buf
        }
        None => BytesMut::with_capacity(min_cap),
    }
}

/// Ensures `buf` is backed by at least `min_cap` capacity, pulling from the worker LIFO cache when empty.
#[inline]
pub fn ensure_io_buf(buf: &mut BytesMut, min_cap: usize) {
    if buf.capacity() == 0 && buf.is_empty() {
        *buf = acquire_io_buf(min_cap);
    } else if buf.capacity() < min_cap {
        buf.reserve(min_cap - buf.len());
    }
}

/// Returns an empty [`BytesMut`] buffer back to the worker's LIFO cache unless it exceeds `shrink_threshold`.
#[inline]
pub fn recycle_io_buf(buf: &mut BytesMut, shrink_threshold: usize) {
    if !buf.is_empty() || buf.capacity() == 0 {
        return;
    }
    let taken = std::mem::take(buf);
    if taken.capacity() <= shrink_threshold {
        LOCAL_IO_BUFS.with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() < LOCAL_IO_BUF_POOL_MAX {
                pool.push(taken);
            }
        });
    }
}

/// An active HTTP/1.1 connection over an asynchronous downstream stream.
#[repr(align(64))]
pub struct Http1ServerConnection<IO> {
    pub stream: IO,
    pub read_buf: BytesMut,
    pub write_buf: BytesMut,
    pub upstream_read_buf: BytesMut,
    pub upstream_write_buf: BytesMut,
    pub close_requested: bool,
    pub current_request_id: Option<http::header::HeaderValue>,
    pub alt_svc: Option<http::header::HeaderValue>,
    pub last_status: u16,
    pub last_bytes_rx: u64,
    pub last_bytes_tx: u64,
    pub last_upstream_ip: u128,
    pub last_upstream_port_be: u16,
    pub body_tee: Option<mpsc::Sender<Http1BodyTeeEvent>>,
    config: Http1Config,
    idle_sleep: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    idle_deadline_sec: u64,
    pub req_sleep: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    pub req_deadline_sec: u64,
}

impl<IO> Drop for Http1ServerConnection<IO> {
    #[inline]
    fn drop(&mut self) {
        let thr = self.config.shrink_threshold;
        if self.read_buf.is_empty() {
            recycle_io_buf(&mut self.read_buf, thr);
        }
        if self.write_buf.is_empty() {
            recycle_io_buf(&mut self.write_buf, thr);
        }
        if self.upstream_read_buf.is_empty() {
            recycle_io_buf(&mut self.upstream_read_buf, thr);
        }
        if self.upstream_write_buf.is_empty() {
            recycle_io_buf(&mut self.upstream_write_buf, 16_384);
        }
    }
}

impl<IO> Http1ServerConnection<IO>
where
    IO: AsyncRead + AsyncWrite + Unpin,
{
    /// Creates a new HTTP/1.1 connection with the given [`Http1Config`].
    ///
    /// Lazily acquires `write_buf`, `upstream_read_buf`, and `upstream_write_buf` from the worker
    /// LIFO buffer pool only while a transaction is in-flight so idle keep-alive connections hold minimal RAM.
    pub fn new(stream: IO, config: Http1Config) -> Self {
        Self {
            stream,
            read_buf: acquire_io_buf(config.initial_buffer_capacity),
            write_buf: BytesMut::new(),
            upstream_read_buf: BytesMut::new(),
            upstream_write_buf: BytesMut::new(),
            close_requested: false,
            current_request_id: None,
            alt_svc: None,
            last_status: 0,
            last_bytes_rx: 0,
            last_bytes_tx: 0,
            last_upstream_ip: 0,
            last_upstream_port_be: 0,
            body_tee: None,
            config,
            idle_sleep: None,
            idle_deadline_sec: 0,
            req_sleep: None,
            req_deadline_sec: 0,
        }
    }

    /// Recycles empty transaction-scoped I/O buffers back to the worker's LIFO cache.
    #[inline]
    pub fn recycle_transaction_buffers(&mut self) {
        let thr = self.config.shrink_threshold;
        recycle_io_buf(&mut self.write_buf, thr);
        recycle_io_buf(&mut self.upstream_read_buf, thr);
        recycle_io_buf(&mut self.upstream_write_buf, 16_384);
    }

    /// Attaches a non-blocking tee channel for mirroring the current request body.
    #[inline]
    pub fn attach_body_tee(&mut self, tx: mpsc::Sender<Http1BodyTeeEvent>) {
        self.body_tee = Some(tx);
    }

    /// Returns a reference to the active configuration used by this connection.
    #[inline]
    pub const fn config(&self) -> &Http1Config {
        &self.config
    }

    /// Compacts read/write buffers if they have grown beyond the shrink threshold
    /// and are currently empty.
    #[inline]
    pub fn compact_buffers(&mut self) {
        if self.read_buf.is_empty() {
            if self.read_buf.capacity() > self.config.shrink_threshold {
                self.read_buf = acquire_io_buf(self.config.initial_buffer_capacity);
            } else {
                ensure_io_buf(&mut self.read_buf, self.config.initial_buffer_capacity);
            }
        }
        self.recycle_transaction_buffers();
    }

    /// Reads and decodes the next HTTP/1.1 request head from the downstream stream.
    ///
    /// Allows callers (e.g. plugin pipeline, auth, WAF header checks) to evaluate
    /// headers and reject malicious or unauthorized requests before reading any body bytes.
    pub async fn next_request_head(
        &mut self,
        enrich: Option<crate::simd::H1IngressEnrich<'_>>,
    ) -> Result<Option<(Http1ServerRequestHead, Http1BodyFraming)>, Http1Outcome> {
        self.current_request_id = None;
        self.body_tee = None;
        if self.close_requested {
            return Ok(None);
        }

        self.compact_buffers();

        loop {
            if let Some((head, framing)) =
                decode_request_head(&mut self.read_buf, &self.config, enrich)?
            {
                let is_http10 = head.version == http::Version::HTTP_10;
                let conn_header = if crate::simd::h1_has_bit(
                    head.headers.proto_mask(),
                    crate::simd::H1_BIT_CONNECTION,
                ) {
                    head.headers
                        .get_prehashed(&crate::simd::H1_KEY_CONNECTION)
                        .and_then(|h| h.to_str().ok())
                } else {
                    None
                };

                if is_http10 {
                    // RFC 9112 Section 9.3: HTTP/1.0 defaults to close unless keep-alive is negotiated
                    if !conn_header.is_some_and(|s| s.eq_ignore_ascii_case("keep-alive")) {
                        self.close_requested = true;
                    }
                } else if conn_header.is_some_and(|s| s.eq_ignore_ascii_case("close")) {
                    self.close_requested = true;
                }

                return Ok(Some((head, framing)));
            }

            let timeout_duration = if self.read_buf.is_empty() {
                std::time::Duration::from_millis(self.config.idle_timeout_ms)
            } else {
                std::time::Duration::from_millis(self.config.header_read_timeout_ms)
            };

            let bytes_read = match read_with_conn_timeout(
                &mut self.stream,
                &mut self.read_buf,
                timeout_duration,
                &mut self.idle_sleep,
                &mut self.idle_deadline_sec,
            )
            .await
            {
                Ok(res) => res,
                Err(Http1Outcome::Timeout) => {
                    if self.read_buf.is_empty() {
                        return Ok(None);
                    } else {
                        return Err(Http1Outcome::Timeout);
                    }
                }
                Err(e) => return Err(e),
            };
            if bytes_read == 0 {
                if self.read_buf.is_empty() {
                    return Ok(None);
                } else {
                    return Err(Http1Outcome::Parse(
                        "Unexpected EOF while reading HTTP request head".into(),
                    ));
                }
            }
        }
    }

    /// Reads and decodes the request body according to the given framing.
    pub async fn read_body(&mut self, framing: Http1BodyFraming) -> Result<Body, Http1Outcome> {
        if framing == Http1BodyFraming::Empty {
            tee_end(&mut self.body_tee);
            return Ok(Body::Empty);
        }

        let idle_timeout = std::time::Duration::from_millis(self.config.idle_timeout_ms);

        loop {
            if let Some(body) = decode_body(&mut self.read_buf, framing, &self.config)? {
                self.last_bytes_rx += body.len() as u64;
                if self.body_tee.is_some() {
                    if !body.is_empty() {
                        tee_chunk(&mut self.body_tee, body.to_bytes());
                    }
                    tee_end(&mut self.body_tee);
                }
                return Ok(body);
            }

            if self.read_buf.len() > self.config.max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(self.read_buf.len()));
            }

            let target_reserve = match framing {
                Http1BodyFraming::ContentLength(total) => {
                    let remaining = total.saturating_sub(self.read_buf.len());
                    remaining.min(self.config.client_body_buffer_size)
                }
                _ => self.config.client_body_buffer_size,
            };
            if self.read_buf.capacity() - self.read_buf.len() < target_reserve {
                self.read_buf.reserve(target_reserve);
            }

            let bytes_read = match read_with_conn_timeout(
                &mut self.stream,
                &mut self.read_buf,
                idle_timeout,
                &mut self.idle_sleep,
                &mut self.idle_deadline_sec,
            )
            .await
            {
                Ok(res) => res,
                Err(Http1Outcome::Timeout) => return Err(Http1Outcome::Timeout),
                Err(e) => return Err(e),
            };
            if bytes_read == 0 {
                return Err(Http1Outcome::Parse(
                    "Unexpected EOF while reading HTTP request body".into(),
                ));
            }
        }
    }

    /// Reads and decodes request body directly into a pre-warmed user-space slab leased from `slab_pool`.
    ///
    /// # Zero-Allocation Invariant
    /// 1. If `framing` is Content-Length and `len <= 65536`, borrows an eager MMU-mapped physical slab
    ///    from `slab_pool`.
    /// 2. Drains any already-buffered bytes from `self.read_buf` into `lease[..buffered]`.
    /// 3. Streams the remaining bytes directly from `self.stream` into `lease[buffered..total]` (Zero heap allocations).
    /// 4. If `slab_pool` is unavailable, payload exceeds 64KB, or framing is chunked, falls back seamlessly
    ///    to standard buffered decoding (`read_body`).
    pub async fn read_body_into_slab(
        &mut self,
        framing: Http1BodyFraming,
        slab_pool: Option<&std::sync::Arc<velda_core::buffer::slab::PayloadSlabPool>>,
    ) -> Result<Body, Http1Outcome> {
        if framing == Http1BodyFraming::Empty {
            tee_end(&mut self.body_tee);
            return Ok(Body::Empty);
        }

        if let Http1BodyFraming::ContentLength(total_len) = framing {
            if total_len == 0 {
                tee_end(&mut self.body_tee);
                return Ok(Body::Empty);
            }
            if total_len > self.config.max_body_size {
                return Err(Http1Outcome::PayloadTooLarge(total_len));
            }

            if let Some(pool) = slab_pool
                && let Some(mut lease) = pool.acquire_for_size(total_len)
            {
                let already_buffered = self.read_buf.len().min(total_len);
                if already_buffered > 0 {
                    let drained = self.read_buf.split_to(already_buffered);
                    lease[..already_buffered].copy_from_slice(&drained);
                }

                let mut current_offset = already_buffered;
                let idle_timeout = std::time::Duration::from_millis(self.config.idle_timeout_ms);

                while current_offset < total_len {
                    let dest = &mut lease[current_offset..total_len];
                    let n = match tokio::time::timeout(idle_timeout, self.stream.read(dest)).await {
                        Ok(Ok(n)) => n,
                        Ok(Err(e)) => return Err(Http1Outcome::Io(e)),
                        Err(_) => return Err(Http1Outcome::Timeout),
                    };
                    if n == 0 {
                        return Err(Http1Outcome::Parse(
                            "Unexpected EOF while reading HTTP request body into slab".into(),
                        ));
                    }
                    current_offset += n;
                }

                self.last_bytes_rx += total_len as u64;
                if self.body_tee.is_some() {
                    tee_chunk(
                        &mut self.body_tee,
                        Bytes::copy_from_slice(&lease[..total_len]),
                    );
                    tee_end(&mut self.body_tee);
                }
                return Ok(Body::from_slab(lease, total_len));
            }
        }

        // Fallback for Chunked, >64KB, or when pool ceiling is reached
        self.read_body(framing).await
    }

    /// Reads and decodes the next full HTTP/1.1 request (head + body).
    pub async fn next_request(&mut self) -> Result<Option<Http1ServerRequest>, Http1Outcome> {
        self.current_request_id = None;
        self.body_tee = None;
        if self.close_requested {
            return Ok(None);
        }

        self.compact_buffers();

        loop {
            if let Some(req) = decode_request(&mut self.read_buf, &self.config)? {
                let is_http10 = req.version == http::Version::HTTP_10;
                let conn_header = req
                    .headers
                    .get(http::header::CONNECTION)
                    .and_then(|h| h.to_str().ok());

                if is_http10 {
                    if !conn_header.is_some_and(|s| s.eq_ignore_ascii_case("keep-alive")) {
                        self.close_requested = true;
                    }
                } else if conn_header.is_some_and(|s| s.eq_ignore_ascii_case("close")) {
                    self.close_requested = true;
                }

                return Ok(Some(req));
            }

            if self.read_buf.len()
                > self
                    .config
                    .max_header_size
                    .saturating_add(self.config.max_body_size)
                    .saturating_add(4096)
            {
                return Err(Http1Outcome::PayloadTooLarge(self.read_buf.len()));
            }

            let timeout_duration = if self.read_buf.is_empty() {
                std::time::Duration::from_millis(self.config.idle_timeout_ms)
            } else {
                std::time::Duration::from_millis(self.config.header_read_timeout_ms)
            };

            let bytes_read = match read_with_conn_timeout(
                &mut self.stream,
                &mut self.read_buf,
                timeout_duration,
                &mut self.idle_sleep,
                &mut self.idle_deadline_sec,
            )
            .await
            {
                Ok(res) => res,
                Err(Http1Outcome::Timeout) => {
                    if self.read_buf.is_empty() {
                        return Ok(None);
                    } else {
                        return Err(Http1Outcome::Timeout);
                    }
                }
                Err(e) => return Err(e),
            };
            if bytes_read == 0 {
                if self.read_buf.is_empty() {
                    return Ok(None);
                } else {
                    return Err(Http1Outcome::Parse(
                        "Unexpected EOF while reading HTTP request".into(),
                    ));
                }
            }
        }
    }

    /// Serializes response head into internal write_buf, automatically injecting the connection's
    /// authoritative L7 Request ID header if not already present in `headers`.
    #[inline]
    pub fn encode_head(
        &mut self,
        version: http::Version,
        status: http::StatusCode,
        headers: &HeaderWorkspace,
        body_len: Option<usize>,
        force_close: bool,
    ) {
        self.last_status = status.as_u16();
        if let Some(len) = body_len {
            self.last_bytes_tx += len as u64;
        }
        let init_cap = self.config.initial_buffer_capacity;
        ensure_io_buf(&mut self.write_buf, init_cap);
        let req_id_bytes = self.current_request_id.as_ref().map(|h| h.as_bytes());
        super::response::encode_head_with_req_id_bytes(
            version,
            status,
            headers,
            body_len,
            force_close,
            req_id_bytes,
            &mut self.write_buf,
        );
    }

    /// Serializes chunked response head into internal write_buf, automatically injecting the
    /// connection's authoritative L7 Request ID header if not already present in `headers`.
    #[inline]
    pub fn encode_chunked_head(
        &mut self,
        version: http::Version,
        status: http::StatusCode,
        headers: &HeaderWorkspace,
        force_close: bool,
    ) {
        self.last_status = status.as_u16();
        let init_cap = self.config.initial_buffer_capacity;
        ensure_io_buf(&mut self.write_buf, init_cap);
        let req_id_bytes = self.current_request_id.as_ref().map(|h| h.as_bytes());
        super::response::encode_chunked_head_with_req_id_bytes(
            version,
            status,
            headers,
            force_close,
            req_id_bytes,
            &mut self.write_buf,
        );
    }

    /// Serializes and flushes an HTTP/1.1 downstream response back to the client.
    ///
    /// Automatically streams the response body with zero-copy transmission and enforces
    /// the authoritative L7 `x-request-id` header invariant.
    pub async fn send_response(
        &mut self,
        response: &Http1ServerResponse,
    ) -> Result<(), Http1Outcome> {
        self.last_status = response.status.as_u16();
        self.last_bytes_tx += response.body.len() as u64;
        ensure_io_buf(&mut self.write_buf, self.config.initial_buffer_capacity);
        let close = send_parts(
            &mut self.stream,
            &mut self.write_buf,
            response.version,
            response.status,
            &response.headers,
            &response.body,
            HeadEncodeOptions {
                body_len: None,
                force_close: self.close_requested,
                request_id: self.current_request_id.as_ref(),
            },
        )
        .await?;
        self.write_buf.clear();
        recycle_io_buf(&mut self.write_buf, self.config.shrink_threshold);

        if close {
            self.close_requested = true;
        }

        Ok(())
    }

    /// Sends a pre-compiled, zero-allocation canonical error response directly to the downstream stream.
    ///
    /// Respects the Single Responsibility Principle (SRP) by keeping HTTP/1.1 ASCII wire formatting
    /// strictly within `velda-http1`. Eliminates dynamic HeaderMap heap allocation and string formatting.
    pub async fn send_early_error(&mut self, status: StatusCode) -> Result<(), Http1Outcome> {
        self.last_status = status.as_u16();
        ensure_io_buf(&mut self.write_buf, self.config.initial_buffer_capacity);
        let res = super::early_response::send_early_error(
            &mut self.stream,
            &mut self.write_buf,
            status,
            self.current_request_id.as_ref(),
            self.alt_svc.as_ref(),
            self.close_requested,
        )
        .await;
        self.write_buf.clear();
        recycle_io_buf(&mut self.write_buf, self.config.shrink_threshold);
        res
    }

    /// Serializes and flushes response head and body separately with authoritative L7 request ID injection.
    pub async fn send_parts(
        &mut self,
        head: &Http1ServerResponseHead,
        body: &Body,
    ) -> Result<(), Http1Outcome> {
        self.last_status = head.status.as_u16();
        self.last_bytes_tx += body.len() as u64;
        ensure_io_buf(&mut self.write_buf, self.config.initial_buffer_capacity);
        let close = send_parts(
            &mut self.stream,
            &mut self.write_buf,
            head.version,
            head.status,
            &head.headers,
            body,
            HeadEncodeOptions {
                body_len: None,
                force_close: self.close_requested,
                request_id: self.current_request_id.as_ref(),
            },
        )
        .await?;
        self.write_buf.clear();
        recycle_io_buf(&mut self.write_buf, self.config.shrink_threshold);

        if close {
            self.close_requested = true;
        }

        Ok(())
    }

    /// Sends the HTTP/1.1 response head configured for progressive chunked streaming.
    ///
    /// Sets `Transfer-Encoding: chunked`, enforces authoritative L7 request ID injection,
    /// and immediately flushes the head to the client.
    pub async fn send_chunked_head(
        &mut self,
        head: &Http1ServerResponseHead,
    ) -> Result<(), Http1Outcome> {
        self.last_status = head.status.as_u16();
        ensure_io_buf(&mut self.write_buf, self.config.initial_buffer_capacity);
        let close = send_chunked_head(
            &mut self.stream,
            &mut self.write_buf,
            head.version,
            head.status,
            &head.headers,
            HeadEncodeOptions {
                body_len: None,
                force_close: self.close_requested,
                request_id: self.current_request_id.as_ref(),
            },
        )
        .await?;
        self.write_buf.clear();
        recycle_io_buf(&mut self.write_buf, self.config.shrink_threshold);

        if close {
            self.close_requested = true;
        }

        Ok(())
    }

    /// Serializes and flushes response head with chunked framing, optionally coalescing
    /// an initial chunk payload and terminal chunk into the same wire transmission.
    pub async fn send_head_coalesced(
        &mut self,
        head: &Http1ServerResponseHead,
        initial_chunk: Option<&[u8]>,
        is_terminated: bool,
    ) -> Result<bool, Http1Outcome> {
        self.last_status = head.status.as_u16();
        if let Some(chunk) = initial_chunk {
            self.last_bytes_tx += chunk.len() as u64;
        }
        ensure_io_buf(&mut self.write_buf, self.config.initial_buffer_capacity);
        let close = send_head_coalesced(
            &mut self.stream,
            &mut self.write_buf,
            head,
            initial_chunk,
            is_terminated,
            HeadEncodeOptions {
                body_len: None,
                force_close: self.close_requested,
                request_id: self.current_request_id.as_ref(),
            },
        )
        .await?;
        self.write_buf.clear();
        recycle_io_buf(&mut self.write_buf, self.config.shrink_threshold);

        if close {
            self.close_requested = true;
        }

        Ok(close)
    }

    /// Transmits raw body bytes directly downstream without chunked framing (for HTTP/1.0 fallback).
    pub async fn send_raw_bytes(&mut self, bytes: &[u8]) -> Result<(), Http1Outcome> {
        self.last_bytes_tx += bytes.len() as u64;
        self.stream
            .write_all(bytes)
            .await
            .map_err(Http1Outcome::Io)?;
        self.stream.flush().await.map_err(Http1Outcome::Io)?;
        Ok(())
    }

    /// Reads the next progressive chunk from the downstream client if the body is chunked.
    ///
    /// Returns `Ok(Some(bytes))` for each chunk payload, and `Ok(None)` when the terminal
    /// chunk (`0\r\n\r\n`) is reached.
    pub async fn read_next_chunk(&mut self) -> Result<Option<bytes::Bytes>, Http1Outcome> {
        loop {
            if let Some(res) = crate::wire::decode_chunk(&mut self.read_buf)? {
                if let Some(ref chunk) = res {
                    self.last_bytes_rx += chunk.len() as u64;
                }
                return Ok(res);
            }

            let idle_timeout = std::time::Duration::from_millis(self.config.idle_timeout_ms);
            let target_reserve = self.config.client_body_buffer_size;
            if self.read_buf.is_empty() {
                if self.read_buf.capacity() < target_reserve
                    || self.read_buf.capacity() > target_reserve * 2
                {
                    self.read_buf = BytesMut::with_capacity(target_reserve);
                }
            } else if self.read_buf.capacity() - self.read_buf.len() < target_reserve {
                self.read_buf.reserve(target_reserve);
            }
            let bytes_read =
                match tokio::time::timeout(idle_timeout, self.stream.read_buf(&mut self.read_buf))
                    .await
                {
                    Ok(res) => res.map_err(Http1Outcome::Io)?,
                    Err(_) => return Err(Http1Outcome::Timeout),
                };
            if bytes_read == 0 {
                if self.read_buf.is_empty() {
                    return Ok(None);
                } else {
                    return Err(Http1Outcome::Parse(
                        "Unexpected EOF while reading chunked body".into(),
                    ));
                }
            }
        }
    }

    /// Transmits `HTTP/1.1 100 Continue\r\n\r\n` to downstream stream (RFC 9110 §10.1.1).
    ///
    /// Unblocks clients that paused transmission waiting for server confirmation before sending body.
    #[inline]
    pub async fn send_100_continue(&mut self) -> Result<(), Http1Outcome> {
        static HTTP_100_CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
        self.stream
            .write_all(HTTP_100_CONTINUE)
            .await
            .map_err(Http1Outcome::Io)?;
        self.stream.flush().await.map_err(Http1Outcome::Io)?;
        Ok(())
    }

    /// Performs a lingering close on downstream stream (RFC 9112 lingering close).
    ///
    /// Shuts down the write half to transmit FIN, then drains any lingering unread incoming bytes
    /// within a short timeout (100ms) to prevent TCP RST from dropping downstream response data.
    pub async fn lingering_close(&mut self) {
        let _ = self.stream.shutdown().await;
        let mut discard = [0u8; 1024];
        let _ = tokio::time::timeout(std::time::Duration::from_millis(100), async {
            loop {
                match self.stream.read(&mut discard).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        })
        .await;
    }
}

/// Runs an async operation guarded by a connection-reused [`tokio::time::Sleep`] quantized
/// against [`velda_core::clock`] (`coarse_sec()` for `>= 1s`, `coarse_millis()` for `< 1s`).
///
/// Polls `fut` once immediately without touching timers or clock state; if pending,
/// arms/reuses `sleep_slot` only when the coarse clock deadline bucket advances, eliminating
/// per-request `tokio::time::timeout` allocations and timer-wheel churn.
/// Returns `Some(T)` on completion or `None` when the timeout elapses.
#[inline]
pub async fn run_with_conn_timeout<F, T>(
    sleep_slot: &mut Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    deadline_slot: &mut u64,
    timeout: std::time::Duration,
    fut: F,
) -> Option<T>
where
    F: std::future::Future<Output = T>,
{
    const SUBSEC_TAG: u64 = 1u64 << 63;

    tokio::pin!(fut);
    let mut armed = false;
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(out) = fut.as_mut().poll(cx) {
            return std::task::Poll::Ready(Some(out));
        }
        if !armed {
            armed = true;
            let timeout_secs = timeout.as_secs();
            let (target, reset_dur) = if timeout_secs > 0 {
                let target_sec = velda_core::clock::coarse_sec() + timeout_secs;
                (target_sec, std::time::Duration::from_secs(timeout_secs + 1))
            } else {
                let timeout_ms = (timeout.as_millis() as u64).max(1);
                let target_ms = (velda_core::clock::coarse_millis() + timeout_ms) | SUBSEC_TAG;
                let slack_ms = timeout_ms.min(100);
                (
                    target_ms,
                    std::time::Duration::from_millis(timeout_ms + slack_ms),
                )
            };
            if *deadline_slot != target || sleep_slot.as_ref().is_none_or(|s| s.is_elapsed()) {
                let tokio_deadline = tokio::time::Instant::now() + reset_dur;
                match sleep_slot.as_mut() {
                    Some(s) => s.as_mut().reset(tokio_deadline),
                    None => *sleep_slot = Some(Box::pin(tokio::time::sleep_until(tokio_deadline))),
                }
                *deadline_slot = target;
            }
        }
        if let Some(s) = sleep_slot.as_mut()
            && std::future::Future::poll(s.as_mut(), cx).is_ready()
        {
            *deadline_slot = 0;
            return std::task::Poll::Ready(None);
        }
        std::task::Poll::Pending
    })
    .await
}

/// Fast-path socket reader: polls stream immediately without registering a timer in Tokio's
/// timer wheel if incoming data has already arrived in the kernel socket receive buffer.
/// Falls back to `run_with_conn_timeout` only when the socket genuinely would block.
#[inline]
pub(crate) async fn read_with_conn_timeout<IO>(
    stream: &mut IO,
    buf: &mut BytesMut,
    timeout_duration: std::time::Duration,
    sleep_slot: &mut Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    deadline_sec_slot: &mut u64,
) -> Result<usize, Http1Outcome>
where
    IO: AsyncRead + Unpin,
{
    if buf.capacity().saturating_sub(buf.len()) < 1024 {
        buf.reserve(4096);
    }

    let poll_res = std::future::poll_fn(|cx| {
        let mut read_buf = tokio::io::ReadBuf::uninit(buf.spare_capacity_mut());
        match std::pin::Pin::new(&mut *stream).poll_read(cx, &mut read_buf) {
            std::task::Poll::Ready(Ok(())) => {
                let filled = read_buf.filled().len();
                unsafe {
                    let new_len = buf.len() + filled;
                    buf.set_len(new_len);
                }
                std::task::Poll::Ready(Some(Ok(filled)))
            }
            std::task::Poll::Ready(Err(e)) => {
                std::task::Poll::Ready(Some(Err(Http1Outcome::Io(e))))
            }
            std::task::Poll::Pending => std::task::Poll::Ready(None),
        }
    })
    .await;

    if let Some(res) = poll_res {
        return res;
    }

    match run_with_conn_timeout(sleep_slot, deadline_sec_slot, timeout_duration, async {
        stream.read_buf(buf).await
    })
    .await
    {
        Some(res) => res.map_err(Http1Outcome::Io),
        None => Err(Http1Outcome::Timeout),
    }
}
