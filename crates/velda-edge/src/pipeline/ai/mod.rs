pub mod http1;
pub mod http2;

use std::io::IoSlice;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::header::{ACCEPT, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HeaderName};
use http::{HeaderValue, Uri};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_ai::cache::{
    CACHE_MAX_SSE_CAPTURE_BYTES, CacheHit, QuantizedVec, SemanticRecord,
    build_embedding_request_json, extract_cache_query, parse_embedding_vector,
};
use velda_ai::error::OpenAiErrorKind;
use velda_ai::metrics::global_ai_metrics;
use velda_ai::quota::AiQuotaLedger;
use velda_ai::scanner::AiEndpointKind;
use velda_core::memory::header::HeaderWorkspace;
use velda_http2::config::Http2Config;
use velda_sock::Connection;
use velda_tls::TlsServerEngine;

use crate::runtime::SharedRuntime;
use crate::runtime::ai::{AiCacheRuntime, AiGatewayRuntime, AiListenerRuntime};
use crate::upstream::ai::{AiTransportKind, AiUpstream};

pub(super) const MAX_HEADER_BYTES: usize = 64 * 1024;
pub(super) const MAX_EMBEDDING_RESP_BYTES: usize = 16 * 1024 * 1024;
pub(super) const SCRATCH_SHRINK_THRESHOLD: usize = 64 * 1024;
pub(super) const SCRATCH_IDLE_CAP: usize = 8 * 1024;

pub(super) struct KeyInflightGuard<'a> {
    pub(super) ledger: &'a AiQuotaLedger,
    pub(super) key_idx: u32,
}

impl Drop for KeyInflightGuard<'_> {
    fn drop(&mut self) {
        self.ledger.release_inflight(self.key_idx);
        global_ai_metrics().dec_inflight();
    }
}

pub(super) struct ModelInflightGuard<'a> {
    pub(super) ledger: &'a AiQuotaLedger,
    pub(super) quota_idx: u32,
}

impl Drop for ModelInflightGuard<'_> {
    fn drop(&mut self) {
        if self.quota_idx != velda_ai::router::NO_MODEL_QUOTA {
            self.ledger.release_inflight(self.quota_idx);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct QuotaChargeCtx<'a> {
    pub(super) key_ledger: &'a AiQuotaLedger,
    pub(super) key_idx: u32,
    pub(super) model_ledger: &'a AiQuotaLedger,
    pub(super) model_quota_idx: u32,
}

impl QuotaChargeCtx<'_> {
    #[inline(always)]
    pub(super) fn charge(&self, core_lane: usize, total_tokens: u64, _now_unix: u64) {
        let b5 = velda_core::clock::bucket_5h();
        let b7 = velda_core::clock::bucket_7d();
        self.key_ledger
            .charge_tokens(core_lane, self.key_idx, total_tokens, b5, b7);
        if self.model_quota_idx != velda_ai::router::NO_MODEL_QUOTA {
            self.model_ledger
                .charge_tokens(core_lane, self.model_quota_idx, total_tokens, b5, b7);
        }
    }
}

pub(super) enum UpstreamForwardErr {
    BeforeHeaders(OpenAiErrorKind),
    MidStreamIo,
}

#[inline(always)]
pub(super) fn shrink_scratch(buf: &mut Vec<u8>) {
    buf.clear();
    if buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
        buf.shrink_to(SCRATCH_IDLE_CAP);
    }
}

pub(super) async fn write_vectored_all<W: AsyncWrite + Unpin>(
    writer: &mut W,
    mut bufs: &mut [IoSlice<'_>],
) -> std::io::Result<()> {
    while !bufs.is_empty() {
        while !bufs.is_empty() && bufs[0].is_empty() {
            bufs = &mut bufs[1..];
        }
        if bufs.is_empty() {
            break;
        }
        let n = writer.write_vectored(bufs).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "write_vectored returned 0",
            ));
        }
        let mut advance = n;
        while !bufs.is_empty() && advance > 0 {
            let len = bufs[0].len();
            if advance >= len {
                advance -= len;
                bufs = &mut bufs[1..];
            } else {
                bufs[0].advance(advance);
                advance = 0;
            }
        }
    }
    Ok(())
}

#[inline(always)]
pub(super) const fn reason_phrase(status: u16) -> &'static [u8] {
    match status {
        200 => b"OK",
        400 => b"Bad Request",
        401 => b"Unauthorized",
        403 => b"Forbidden",
        404 => b"Not Found",
        405 => b"Method Not Allowed",
        413 => b"Payload Too Large",
        425 => b"Too Early",
        429 => b"Too Many Requests",
        502 => b"Bad Gateway",
        503 => b"Service Unavailable",
        504 => b"Gateway Timeout",
        _ => b"Error",
    }
}

pub(super) fn build_models_list_json(
    ai_rt: &AiGatewayRuntime,
    listener: &AiListenerRuntime,
    key_idx: u32,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.extend_from_slice(b"{\"object\":\"list\",\"data\":[");
    let mut first = true;
    for (model_bytes, slot) in listener.models.mappings.iter() {
        if !ai_rt.keys.is_model_id_allowed(key_idx, slot.model_id) {
            continue;
        }
        if !first {
            out.push(b',');
        }
        first = false;
        out.extend_from_slice(b"{\"id\":\"");
        out.extend_from_slice(model_bytes);
        out.extend_from_slice(
            b"\",\"object\":\"model\",\"created\":0,\"owned_by\":\"velda-edge\"}",
        );
    }
    out.extend_from_slice(b"]}");
}

pub(super) fn build_h2_upstream_request(
    upstream: &AiUpstream,
    req_path: &[u8],
    endpoint_kind: AiEndpointKind,
) -> Result<(Uri, HeaderWorkspace), OpenAiErrorKind> {
    let scheme = if upstream.is_tls { "https" } else { "http" };
    let path_str = std::str::from_utf8(req_path).map_err(|_| OpenAiErrorKind::InvalidJson)?;
    let full_path = if upstream.base_path.is_empty() {
        path_str.to_string()
    } else {
        let mut s = String::with_capacity(upstream.base_path.len() + path_str.len());
        s.push_str(&upstream.base_path);
        s.push_str(path_str);
        s
    };
    let uri = Uri::builder()
        .scheme(scheme)
        .authority(upstream.host_header.as_ref())
        .path_and_query(full_path.as_str())
        .build()
        .map_err(|_| OpenAiErrorKind::UpstreamBadGateway)?;

    let mut headers = HeaderWorkspace::empty(8);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        ACCEPT,
        if endpoint_kind.requires_streaming() {
            HeaderValue::from_static("text/event-stream")
        } else {
            HeaderValue::from_static("application/json")
        },
    );
    if let Some(key) = upstream.provider_api_key.as_deref() {
        let mut bearer = Vec::with_capacity(7 + key.len());
        bearer.extend_from_slice(b"Bearer ");
        bearer.extend_from_slice(key);
        if let Ok(val) = HeaderValue::from_bytes(&bearer) {
            headers.insert(AUTHORIZATION, val);
        }
    }
    Ok((uri, headers))
}

pub(super) fn build_json_headers() -> HeaderWorkspace {
    let mut h = HeaderWorkspace::empty(4);
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h
}

pub(super) fn build_sse_headers(
    status: u16,
    cache_header: Option<&'static str>,
) -> HeaderWorkspace {
    let mut h = HeaderWorkspace::empty(6);
    if status == 200 {
        h.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else {
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }
    if let Some(v) = cache_header {
        h.insert(
            HeaderName::from_static("x-velda-cache"),
            HeaderValue::from_static(v),
        );
    }
    h
}

pub(super) struct CacheLookupState {
    pub(super) namespace_hash: u128,
    pub(super) exact_hash: u128,
    pub(super) qvec: Option<QuantizedVec>,
}

pub(super) struct SseCaptureBuf {
    buf: Vec<u8>,
    overflowed: bool,
}

impl SseCaptureBuf {
    #[inline]
    pub(super) fn new() -> Self {
        Self {
            buf: Vec::with_capacity(4096),
            overflowed: false,
        }
    }

    #[inline]
    pub(super) fn push(&mut self, chunk: &[u8]) {
        if self.overflowed {
            return;
        }
        if self.buf.len().saturating_add(chunk.len()) > CACHE_MAX_SSE_CAPTURE_BYTES {
            self.buf.clear();
            self.overflowed = true;
            return;
        }
        self.buf.extend_from_slice(chunk);
    }

    #[inline]
    pub(super) fn finish(self) -> Option<Vec<u8>> {
        if self.overflowed || self.buf.is_empty() {
            None
        } else {
            Some(self.buf)
        }
    }
}

#[inline]
pub(super) fn header_disables_cache(val: &[u8]) -> bool {
    val.windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"no-store") || w.eq_ignore_ascii_case(b"no-cache"))
}

pub(super) async fn lookup_ai_cache(
    cache_rt: &AiCacheRuntime,
    key_idx: u32,
    model: &[u8],
    body: &[u8],
    bypass: bool,
    now_sec: u64,
) -> (Option<CacheHit>, Option<CacheLookupState>) {
    if bypass {
        return (None, None);
    }
    let Some(query) = extract_cache_query(key_idx, model, body) else {
        return (None, None);
    };

    if let Some(hit) = cache_rt.cache.get_l1(query.exact_hash, now_sec) {
        return (Some(hit), None);
    }

    if !cache_rt.cache.semantic_enabled {
        return (
            None,
            Some(CacheLookupState {
                namespace_hash: query.namespace_hash,
                exact_hash: query.exact_hash,
                qvec: None,
            }),
        );
    }

    let Some(ref emb_up) = cache_rt.embedding_upstream else {
        return (
            None,
            Some(CacheLookupState {
                namespace_hash: query.namespace_hash,
                exact_hash: query.exact_hash,
                qvec: None,
            }),
        );
    };

    let Some(qvec) =
        fetch_embedding_vector(emb_up, &cache_rt.embedding_model, query.query_text).await
    else {
        return (
            None,
            Some(CacheLookupState {
                namespace_hash: query.namespace_hash,
                exact_hash: query.exact_hash,
                qvec: None,
            }),
        );
    };

    if cache_rt
        .cache
        .l2_needs_hydrate(query.namespace_hash, now_sec)
        && let Some(ref store) = cache_rt.store
        && let Ok(records) = store
            .fetch_namespace(
                query.namespace_hash,
                cache_rt.cache.max_l2_candidates,
                now_sec,
            )
            .await
    {
        cache_rt
            .cache
            .hydrate_l2_namespace(query.namespace_hash, records, now_sec);
    }

    if let Some(hit) = cache_rt
        .cache
        .search_l2(query.namespace_hash, &qvec, now_sec)
    {
        cache_rt.cache.put_l1(
            query.exact_hash,
            Arc::clone(&hit.payload),
            hit.total_tokens,
            now_sec,
        );
        return (Some(hit), None);
    }

    (
        None,
        Some(CacheLookupState {
            namespace_hash: query.namespace_hash,
            exact_hash: query.exact_hash,
            qvec: Some(qvec),
        }),
    )
}

pub(super) fn store_ai_cache_miss(
    cache_rt: &Arc<AiCacheRuntime>,
    core_lane: usize,
    state: CacheLookupState,
    payload: Vec<u8>,
    total_tokens: u64,
    now_sec: u64,
) {
    let payload_arc: Arc<[u8]> = Arc::from(payload);
    cache_rt.cache.put_l1(
        state.exact_hash,
        Arc::clone(&payload_arc),
        total_tokens,
        now_sec,
    );

    if let Some(qvec) = state.qvec {
        let rec = SemanticRecord {
            exact_hash: state.exact_hash,
            expires_at_sec: now_sec.saturating_add(cache_rt.cache.ttl_secs),
            total_tokens,
            scale: qvec.scale,
            qvec: qvec.data,
            payload: payload_arc,
        };
        cache_rt
            .cache
            .put_l2(state.namespace_hash, rec.clone(), now_sec);
        if let Some(ref wq) = cache_rt.write_queue {
            wq.enqueue(core_lane, state.namespace_hash, rec);
        }
    }
}

async fn fetch_embedding_vector(
    upstream: &AiUpstream,
    model: &str,
    query_text: &str,
) -> Option<QuantizedVec> {
    let mut req_body = Vec::new();
    build_embedding_request_json(model, query_text, &mut req_body);

    if upstream.transport == AiTransportKind::Http2 {
        let lease = upstream.acquire_http2(0).await.ok()?;
        let (uri, headers) =
            build_h2_upstream_request(upstream, b"/v1/embeddings", AiEndpointKind::Embeddings)
                .ok()?;
        let (resp_fut, mut send_stream) = lease
            .client
            .send_request(velda_core::HttpMethod::Post, uri, headers, false)
            .await
            .ok()?;
        send_stream.send_data(Bytes::from(req_body), true).ok()?;
        let mut resp = tokio::time::timeout(upstream.ttft_timeout, resp_fut)
            .await
            .ok()?
            .ok()?;
        if resp.status.as_u16() != 200 {
            return None;
        }
        let mut body_out = Vec::with_capacity(4096);
        while let Some(chunk) = resp.body.recv_chunk().await.ok()? {
            if body_out.len().saturating_add(chunk.len()) > MAX_EMBEDDING_RESP_BYTES {
                return None;
            }
            body_out.extend_from_slice(&chunk);
        }
        return parse_embedding_vector(&body_out);
    }

    let mut lease = upstream.acquire(0).await.ok()?;
    let mut hdr_buf = Vec::with_capacity(256);
    hdr_buf.extend_from_slice(b"POST ");
    if !upstream.base_path.is_empty() {
        hdr_buf.extend_from_slice(upstream.base_path.as_bytes());
    }
    hdr_buf.extend_from_slice(b"/v1/embeddings HTTP/1.1\r\nHost: ");
    hdr_buf.extend_from_slice(upstream.host_header.as_bytes());
    hdr_buf.extend_from_slice(b"\r\nContent-Type: application/json\r\nAccept: application/json");
    if let Some(key) = upstream.provider_api_key.as_deref() {
        hdr_buf.extend_from_slice(b"\r\nAuthorization: Bearer ");
        hdr_buf.extend_from_slice(key);
    }
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(b"\r\nContent-Length: ");
    hdr_buf.extend_from_slice(ibuf.format(req_body.len()).as_bytes());
    hdr_buf.extend_from_slice(b"\r\nConnection: keep-alive\r\n\r\n");

    let mut slices = [IoSlice::new(&hdr_buf), IoSlice::new(&req_body)];
    if write_vectored_all(&mut *lease, &mut slices).await.is_err() || lease.flush().await.is_err() {
        lease.mark_closed();
        return None;
    }

    let mut resp_buf = Vec::with_capacity(8192);
    let header_end = loop {
        if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if resp_buf.len() > MAX_HEADER_BYTES {
            lease.mark_closed();
            return None;
        }
        resp_buf.reserve(4096);
        let n = tokio::time::timeout(upstream.ttft_timeout, lease.read_buf(&mut resp_buf))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            lease.mark_closed();
            return None;
        }
    };

    let head = &resp_buf[..header_end];
    let status = parse_status_code(head).unwrap_or(502);
    let is_chunked = header_has_chunked(head);
    let upstream_close = header_has_close(head);
    let content_length = parse_content_length(head);
    if upstream_close || (!is_chunked && content_length.is_none()) {
        lease.mark_closed();
    }

    let mut plain = Vec::with_capacity(4096);
    if is_chunked {
        let mut decoder = StreamChunkDecoder::new();
        decoder.push(&resp_buf[header_end..], &mut plain);
        while !decoder.done {
            resp_buf.clear();
            resp_buf.reserve(8192);
            let n = lease.read_buf(&mut resp_buf).await.ok()?;
            if n == 0 {
                lease.mark_closed();
                break;
            }
            if plain.len().saturating_add(n) > MAX_EMBEDDING_RESP_BYTES {
                lease.mark_closed();
                return None;
            }
            decoder.push(&resp_buf, &mut plain);
        }
    } else {
        plain.extend_from_slice(&resp_buf[header_end..]);
        let target = content_length.unwrap_or(MAX_EMBEDDING_RESP_BYTES);
        while plain.len() < target {
            let to_read = (target - plain.len()).min(16384);
            plain.reserve(to_read);
            let n = (&mut *lease)
                .take(to_read as u64)
                .read_buf(&mut plain)
                .await
                .ok()?;
            if n == 0 {
                lease.mark_closed();
                break;
            }
            if plain.len() > MAX_EMBEDDING_RESP_BYTES {
                lease.mark_closed();
                return None;
            }
        }
    }

    if status != 200 {
        return None;
    }
    parse_embedding_vector(&plain)
}

pub(super) fn parse_status_code(head: &[u8]) -> Option<u16> {
    let line = head.split(|&b| b == b'\n').next()?;
    let mut parts = line.split(|&b| b == b' ');
    let _ver = parts.next()?;
    let code = parts.next()?;
    std::str::from_utf8(code).ok()?.trim().parse::<u16>().ok()
}

pub(super) fn header_has_chunked(head: &[u8]) -> bool {
    for raw in head.split(|&b| b == b'\n').skip(1) {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"transfer-encoding")
            && line[colon + 1..]
                .windows(7)
                .any(|w| w.eq_ignore_ascii_case(b"chunked"))
        {
            return true;
        }
    }
    false
}

pub(super) fn header_has_close(head: &[u8]) -> bool {
    for raw in head.split(|&b| b == b'\n').skip(1) {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"connection")
            && line[colon + 1..]
                .windows(5)
                .any(|w| w.eq_ignore_ascii_case(b"close"))
        {
            return true;
        }
    }
    false
}

pub(super) fn parse_content_length(head: &[u8]) -> Option<usize> {
    for raw in head.split(|&b| b == b'\n').skip(1) {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"content-length") {
            return std::str::from_utf8(&line[colon + 1..])
                .ok()?
                .trim()
                .parse::<usize>()
                .ok();
        }
    }
    None
}

enum ChunkState {
    SizeLine,
    Data(usize),
    DataCrLf(usize),
    Trailer,
}

pub(super) struct StreamChunkDecoder {
    state: ChunkState,
    line_buf: Vec<u8>,
    pub(super) done: bool,
}

impl StreamChunkDecoder {
    pub(super) fn new() -> Self {
        Self {
            state: ChunkState::SizeLine,
            line_buf: Vec::with_capacity(32),
            done: false,
        }
    }

    pub(super) fn push(&mut self, mut src: &[u8], out: &mut Vec<u8>) {
        while !src.is_empty() && !self.done {
            match self.state {
                ChunkState::SizeLine => {
                    if let Some(pos) = src.iter().position(|&b| b == b'\n') {
                        self.line_buf.extend_from_slice(&src[..pos]);
                        src = &src[pos + 1..];
                        let trimmed = self.line_buf.strip_suffix(b"\r").unwrap_or(&self.line_buf);
                        let size = std::str::from_utf8(trimmed)
                            .ok()
                            .and_then(|s| s.split(';').next())
                            .and_then(|s| usize::from_str_radix(s.trim(), 16).ok())
                            .unwrap_or(0);
                        self.line_buf.clear();
                        if size == 0 {
                            self.state = ChunkState::Trailer;
                        } else {
                            self.state = ChunkState::Data(size);
                        }
                    } else {
                        self.line_buf.extend_from_slice(src);
                        src = &[];
                    }
                }
                ChunkState::Data(rem) => {
                    let take = rem.min(src.len());
                    out.extend_from_slice(&src[..take]);
                    src = &src[take..];
                    if take == rem {
                        self.state = ChunkState::DataCrLf(2);
                    } else {
                        self.state = ChunkState::Data(rem - take);
                    }
                }
                ChunkState::DataCrLf(rem) => {
                    let take = rem.min(src.len());
                    src = &src[take..];
                    if take == rem {
                        self.state = ChunkState::SizeLine;
                    } else {
                        self.state = ChunkState::DataCrLf(rem - take);
                    }
                }
                ChunkState::Trailer => {
                    if let Some(pos) = src.iter().position(|&b| b == b'\n') {
                        let before = &src[..pos];
                        let empty =
                            self.line_buf.is_empty() && (before.is_empty() || before == b"\r");
                        self.line_buf.clear();
                        src = &src[pos + 1..];
                        if empty {
                            self.done = true;
                        }
                    } else {
                        self.line_buf.extend_from_slice(src);
                        src = &[];
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_ai_tcp(
    connection: Connection,
    listener_id: Arc<str>,
    tls_enabled: bool,
    max_body_bytes: usize,
    idle_timeout: Duration,
    http2_config: Arc<Http2Config>,
    shared_runtime: SharedRuntime,
) {
    let listener_hash = velda_core::fnv1a_hash_32(listener_id.as_ref());
    let peer_ip = connection.peer_ip;
    let local_ip = connection.local_ip;
    let local_port_be = connection.local_port_be;

    if tls_enabled {
        let rt = shared_runtime.load();
        let Some(tls_server) = rt.tls_server.as_ref() else {
            tracing::error!(
                listener = %listener_id,
                "TLS enabled on AI listener, but no TLS server engine is compiled"
            );
            return;
        };
        let accepted = match tls_server.accept(connection).await {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!(listener = %listener_id, error = %e, "AI listener TLS handshake failed");
                return;
            }
        };
        let alpn = TlsServerEngine::extract_alpn(&accepted.stream);
        drop(rt);
        if alpn.as_deref() == Some("h2") {
            http2::serve_ai_http2(
                accepted.stream,
                listener_hash,
                max_body_bytes,
                idle_timeout,
                http2_config,
                peer_ip,
                local_ip,
                local_port_be,
                true,
                shared_runtime,
            )
            .await;
        } else {
            http1::serve_ai_http1(
                accepted.stream,
                listener_hash,
                max_body_bytes,
                idle_timeout,
                shared_runtime,
            )
            .await;
        }
    } else {
        http1::serve_ai_http1(
            connection.stream,
            listener_hash,
            max_body_bytes,
            idle_timeout,
            shared_runtime,
        )
        .await;
    }
}
