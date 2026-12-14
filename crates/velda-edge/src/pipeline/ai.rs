use std::io::IoSlice;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_ai::auth::extract_bearer;
use velda_ai::error::OpenAiErrorKind;
use velda_ai::metrics::global_ai_metrics;
use velda_ai::quota::AiQuotaLedger;
use velda_ai::scanner::{
    AiEndpointKind, SseUsageScanner, ensure_include_usage, match_openai_path, scan_openai_request,
    scan_usage,
};
use velda_sock::Connection;

use crate::runtime::SharedRuntime;
use crate::runtime::ai::{AiGatewayRuntime, AiListenerRuntime};
use crate::upstream::ai::AiUpstream;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_EMBEDDING_RESP_BYTES: usize = 16 * 1024 * 1024;
const SCRATCH_SHRINK_THRESHOLD: usize = 64 * 1024;
const SCRATCH_IDLE_CAP: usize = 8 * 1024;

struct KeyInflightGuard<'a> {
    ledger: &'a AiQuotaLedger,
    key_idx: u32,
}

impl Drop for KeyInflightGuard<'_> {
    fn drop(&mut self) {
        self.ledger.release_inflight(self.key_idx);
        global_ai_metrics().dec_inflight();
    }
}

#[inline(always)]
fn shrink_scratch(buf: &mut Vec<u8>) {
    buf.clear();
    if buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
        buf.shrink_to(SCRATCH_IDLE_CAP);
    }
}

async fn write_vectored_all<W: AsyncWrite + Unpin>(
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

pub async fn handle_ai_tcp(
    connection: Connection,
    listener_id: Arc<str>,
    tls_enabled: bool,
    max_body_bytes: usize,
    idle_timeout: Duration,
    shared_runtime: SharedRuntime,
) {
    let listener_hash = velda_core::fnv1a_hash_32(listener_id.as_ref());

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
        drop(rt);
        serve_ai_http1(
            accepted.stream,
            listener_hash,
            max_body_bytes,
            idle_timeout,
            shared_runtime,
        )
        .await;
    } else {
        serve_ai_http1(
            connection.stream,
            listener_hash,
            max_body_bytes,
            idle_timeout,
            shared_runtime,
        )
        .await;
    }
}

async fn write_openai_error<S: AsyncWrite + Unpin>(
    stream: &mut S,
    hdr_buf: &mut Vec<u8>,
    err: OpenAiErrorKind,
    keep_alive: bool,
) -> std::io::Result<()> {
    let status = err.status_code();
    global_ai_metrics().record_request(status);
    let body = err.body_json();
    let conn = if keep_alive { "keep-alive" } else { "close" };
    hdr_buf.clear();
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(b"HTTP/1.1 ");
    hdr_buf.extend_from_slice(ibuf.format(status).as_bytes());
    hdr_buf.extend_from_slice(b" ");
    hdr_buf.extend_from_slice(reason_phrase(status));
    hdr_buf.extend_from_slice(b"\r\nContent-Type: application/json\r\nContent-Length: ");
    hdr_buf.extend_from_slice(ibuf.format(body.len()).as_bytes());
    hdr_buf.extend_from_slice(b"\r\nConnection: ");
    hdr_buf.extend_from_slice(conn.as_bytes());
    hdr_buf.extend_from_slice(b"\r\n\r\n");
    let mut slices = [IoSlice::new(hdr_buf), IoSlice::new(body)];
    write_vectored_all(stream, &mut slices).await?;
    stream.flush().await
}

#[inline(always)]
const fn reason_phrase(status: u16) -> &'static [u8] {
    match status {
        200 => b"OK",
        400 => b"Bad Request",
        401 => b"Unauthorized",
        403 => b"Forbidden",
        404 => b"Not Found",
        405 => b"Method Not Allowed",
        413 => b"Payload Too Large",
        429 => b"Too Many Requests",
        502 => b"Bad Gateway",
        503 => b"Service Unavailable",
        504 => b"Gateway Timeout",
        _ => b"Error",
    }
}

async fn write_models_list<S: AsyncWrite + Unpin>(
    stream: &mut S,
    hdr_buf: &mut Vec<u8>,
    body_buf: &mut Vec<u8>,
    ai_rt: &AiGatewayRuntime,
    listener: &AiListenerRuntime,
    key_idx: u32,
    keep_alive: bool,
) -> std::io::Result<()> {
    body_buf.clear();
    body_buf.extend_from_slice(b"{\"object\":\"list\",\"data\":[");
    let mut first = true;
    for (model_bytes, _) in listener.models.mappings() {
        if !ai_rt.keys.is_model_allowed(key_idx, model_bytes) {
            continue;
        }
        if !first {
            body_buf.push(b',');
        }
        first = false;
        body_buf.extend_from_slice(b"{\"id\":\"");
        body_buf.extend_from_slice(model_bytes);
        body_buf.extend_from_slice(
            b"\",\"object\":\"model\",\"created\":0,\"owned_by\":\"velda-edge\"}",
        );
    }
    body_buf.extend_from_slice(b"]}");

    global_ai_metrics().record_request(200);
    hdr_buf.clear();
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ",
    );
    hdr_buf.extend_from_slice(ibuf.format(body_buf.len()).as_bytes());
    hdr_buf.extend_from_slice(if keep_alive {
        b"\r\nConnection: keep-alive\r\n\r\n"
    } else {
        b"\r\nConnection: close\r\n\r\n"
    });
    let mut slices = [IoSlice::new(hdr_buf), IoSlice::new(body_buf)];
    write_vectored_all(stream, &mut slices).await?;
    stream.flush().await
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Span {
    start: u32,
    end: u32,
}

impl Span {
    #[inline(always)]
    fn slice(self, buf: &[u8]) -> &[u8] {
        &buf[self.start as usize..self.end as usize]
    }
}

#[repr(C)]
struct ParsedHttpHead {
    content_length: Option<usize>,
    header_end: usize,
    auth: Option<Span>,
    method: Span,
    path: Span,
    chunked: bool,
    keep_alive: bool,
}

const _: () = {
    assert!(std::mem::size_of::<Span>() == 8);
    assert!(std::mem::size_of::<ParsedHttpHead>() <= 64);
};

async fn read_http_head<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    idle_timeout: Duration,
) -> Result<Option<ParsedHttpHead>, OpenAiErrorKind> {
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(OpenAiErrorKind::PayloadTooLarge);
        }
        let read_res = tokio::time::timeout(idle_timeout, stream.read(&mut tmp)).await;
        let Ok(Ok(n)) = read_res else {
            return Ok(None);
        };
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let head = &buf[..header_end - 4];
    let first_nl = head.iter().position(|&b| b == b'\n').unwrap_or(head.len());
    let req_line_end = if first_nl > 0 && head[first_nl - 1] == b'\r' {
        first_nl - 1
    } else {
        first_nl
    };
    let req_line = &head[..req_line_end];
    let Some(sp1) = req_line.iter().position(|&b| b == b' ') else {
        return Err(OpenAiErrorKind::InvalidJson);
    };
    let method = Span {
        start: 0,
        end: sp1 as u32,
    };
    let rest_after_m = &req_line[sp1 + 1..];
    let sp2 = rest_after_m
        .iter()
        .position(|&b| b == b' ')
        .unwrap_or(rest_after_m.len());
    let path = Span {
        start: (sp1 + 1) as u32,
        end: (sp1 + 1 + sp2) as u32,
    };
    let version = if sp2 < rest_after_m.len() {
        &rest_after_m[sp2 + 1..]
    } else {
        b"HTTP/1.1"
    };
    let mut keep_alive = !version.eq_ignore_ascii_case(b"HTTP/1.0");
    let mut auth = None;
    let mut content_length = None;
    let mut chunked = false;

    let mut cursor = if first_nl < head.len() {
        first_nl + 1
    } else {
        head.len()
    };
    while cursor < head.len() {
        let rel_nl = head[cursor..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(head.len() - cursor);
        let line_start = cursor;
        let mut line_end = cursor + rel_nl;
        cursor = if line_end < head.len() {
            line_end + 1
        } else {
            head.len()
        };
        if line_end > line_start && head[line_end - 1] == b'\r' {
            line_end -= 1;
        }
        let line = &head[line_start..line_end];
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = &line[..colon];
        let mut v_start = line_start + colon + 1;
        while v_start < line_end && (head[v_start] == b' ' || head[v_start] == b'\t') {
            v_start += 1;
        }
        let val = &head[v_start..line_end];
        if name.eq_ignore_ascii_case(b"authorization") {
            auth = Some(Span {
                start: v_start as u32,
                end: line_end as u32,
            });
        } else if name.eq_ignore_ascii_case(b"content-length") {
            content_length = std::str::from_utf8(val)
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok());
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
            if val.windows(7).any(|w| w.eq_ignore_ascii_case(b"chunked")) {
                chunked = true;
            }
        } else if name.eq_ignore_ascii_case(b"connection") {
            if val.eq_ignore_ascii_case(b"close") {
                keep_alive = false;
            } else if val.eq_ignore_ascii_case(b"keep-alive") {
                keep_alive = true;
            }
        }
    }

    Ok(Some(ParsedHttpHead {
        method,
        path,
        auth,
        content_length,
        chunked,
        keep_alive,
        header_end,
    }))
}

async fn read_bounded_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    read_buf: &mut Vec<u8>,
    chunked: bool,
    content_length: Option<usize>,
    max_body_bytes: usize,
    out: &mut Vec<u8>,
) -> Result<(), OpenAiErrorKind> {
    out.clear();
    if chunked {
        let mut tmp = [0u8; 4096];
        loop {
            let line_end = loop {
                if let Some(pos) = read_buf.windows(2).position(|w| w == b"\r\n") {
                    break pos;
                }
                let n = stream
                    .read(&mut tmp)
                    .await
                    .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                if n == 0 {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                read_buf.extend_from_slice(&tmp[..n]);
            };
            let size_hex = std::str::from_utf8(&read_buf[..line_end])
                .map_err(|_| OpenAiErrorKind::InvalidJson)?
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let chunk_len =
                usize::from_str_radix(size_hex, 16).map_err(|_| OpenAiErrorKind::InvalidJson)?;
            read_buf.drain(..line_end + 2);
            if chunk_len == 0 {
                while read_buf.len() < 2 {
                    let n = stream
                        .read(&mut tmp)
                        .await
                        .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                    if n == 0 {
                        break;
                    }
                    read_buf.extend_from_slice(&tmp[..n]);
                }
                if read_buf.len() >= 2 {
                    read_buf.drain(..2);
                }
                return Ok(());
            }
            if out.len().saturating_add(chunk_len) > max_body_bytes {
                return Err(OpenAiErrorKind::PayloadTooLarge);
            }
            let need = chunk_len + 2;
            while read_buf.len() < need {
                let n = stream
                    .read(&mut tmp)
                    .await
                    .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                if n == 0 {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                read_buf.extend_from_slice(&tmp[..n]);
            }
            out.extend_from_slice(&read_buf[..chunk_len]);
            read_buf.drain(..need);
        }
    }

    let cl = content_length.unwrap_or(0);
    if cl > max_body_bytes {
        return Err(OpenAiErrorKind::PayloadTooLarge);
    }
    if cl == 0 {
        return Ok(());
    }
    let take_now = cl.min(read_buf.len());
    out.reserve(cl);
    if take_now > 0 {
        out.extend_from_slice(&read_buf[..take_now]);
        read_buf.drain(..take_now);
    }
    while out.len() < cl {
        let rem = (cl - out.len()) as u64;
        let n = stream
            .take(rem)
            .read_buf(out)
            .await
            .map_err(|_| OpenAiErrorKind::InvalidJson)?;
        if n == 0 {
            return Err(OpenAiErrorKind::InvalidJson);
        }
    }
    Ok(())
}

async fn serve_ai_http1<S>(
    mut stream: S,
    listener_hash: u32,
    default_max_body: usize,
    default_idle: Duration,
    shared_runtime: SharedRuntime,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut read_buf = Vec::with_capacity(SCRATCH_IDLE_CAP);
    let mut body_buf = Vec::with_capacity(4096);
    let mut inject_buf = Vec::with_capacity(4096);
    let mut hdr_buf = Vec::with_capacity(512);
    let mut resp_buf = Vec::with_capacity(4096);
    let mut plain_buf = Vec::with_capacity(8192);
    let mut path_buf = [0u8; 256];

    loop {
        let rt = shared_runtime.load();
        let ai_rt = Arc::clone(&rt.ai);
        let Some(listener) = ai_rt.listener(listener_hash).cloned() else {
            let _ = write_openai_error(
                &mut stream,
                &mut hdr_buf,
                OpenAiErrorKind::ModelUnavailable,
                false,
            )
            .await;
            return;
        };
        drop(rt);

        let idle_timeout = listener.idle_timeout.max(default_idle);
        let max_body = listener.max_body_bytes.min(default_max_body).max(1024);

        let req = match read_http_head(&mut stream, &mut read_buf, idle_timeout).await {
            Ok(Some(v)) => v,
            Ok(None) => return,
            Err(err) => {
                let _ = write_openai_error(&mut stream, &mut hdr_buf, err, false).await;
                return;
            }
        };

        let keep_alive = req.keep_alive;
        let path_slice = req.path.slice(&read_buf);
        let path_len = path_slice.len().min(path_buf.len());
        path_buf[..path_len].copy_from_slice(&path_slice[..path_len]);

        let endpoint_kind_res = match_openai_path(req.method.slice(&read_buf), path_slice);
        let now_unix = velda_core::clock::coarse_sec();
        let auth_res = match req.auth.and_then(|s| extract_bearer(s.slice(&read_buf))) {
            Some(token) => ai_rt.keys.authenticate(token, now_unix),
            None => Err(OpenAiErrorKind::Unauthorized),
        };
        read_buf.drain(..req.header_end);

        let endpoint_kind = match endpoint_kind_res {
            Ok(k) => k,
            Err(err) => {
                let _ = read_bounded_body(
                    &mut stream,
                    &mut read_buf,
                    req.chunked,
                    req.content_length,
                    max_body,
                    &mut body_buf,
                )
                .await;
                let _ = write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive).await;
                if !keep_alive {
                    return;
                }
                shrink_scratch(&mut body_buf);
                continue;
            }
        };

        let key_idx = match auth_res {
            Ok(idx) => idx,
            Err(err) => {
                let _ = write_openai_error(&mut stream, &mut hdr_buf, err, false).await;
                return;
            }
        };

        if endpoint_kind == AiEndpointKind::ListModels {
            if write_models_list(
                &mut stream,
                &mut hdr_buf,
                &mut body_buf,
                &ai_rt,
                &listener,
                key_idx,
                keep_alive,
            )
            .await
            .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        if let Err(err) = read_bounded_body(
            &mut stream,
            &mut read_buf,
            req.chunked,
            req.content_length,
            max_body,
            &mut body_buf,
        )
        .await
        {
            let _ = write_openai_error(&mut stream, &mut hdr_buf, err, false).await;
            return;
        }

        let scan = match scan_openai_request(&body_buf) {
            Ok(s) => s,
            Err(err) => {
                if write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
                shrink_scratch(&mut body_buf);
                continue;
            }
        };

        if scan.model.is_empty() {
            if write_openai_error(
                &mut stream,
                &mut hdr_buf,
                OpenAiErrorKind::MissingModel,
                keep_alive,
            )
            .await
            .is_err()
                || !keep_alive
            {
                return;
            }
            shrink_scratch(&mut body_buf);
            continue;
        }

        if endpoint_kind.requires_streaming() && scan.stream != Some(true) {
            if write_openai_error(
                &mut stream,
                &mut hdr_buf,
                OpenAiErrorKind::StreamingRequired,
                keep_alive,
            )
            .await
            .is_err()
                || !keep_alive
            {
                return;
            }
            shrink_scratch(&mut body_buf);
            continue;
        }

        if !ai_rt.keys.is_model_allowed(key_idx, scan.model) {
            if write_openai_error(
                &mut stream,
                &mut hdr_buf,
                OpenAiErrorKind::ModelNotAllowed,
                keep_alive,
            )
            .await
            .is_err()
                || !keep_alive
            {
                return;
            }
            shrink_scratch(&mut body_buf);
            continue;
        }

        let upstream_idx = match listener.models.resolve_model(scan.model) {
            Ok(u) => u,
            Err(err) => {
                if write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
                shrink_scratch(&mut body_buf);
                continue;
            }
        };

        let Some(upstream) = listener.upstreams.get(upstream_idx as usize) else {
            let _ = write_openai_error(
                &mut stream,
                &mut hdr_buf,
                OpenAiErrorKind::ModelUnavailable,
                keep_alive,
            )
            .await;
            shrink_scratch(&mut body_buf);
            continue;
        };

        let core_lane = velda_core::worker::current_core_lane();
        if let Err(err) = listener.ledger.try_acquire_inflight(key_idx) {
            global_ai_metrics().inc_quota_rejected();
            if write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            shrink_scratch(&mut body_buf);
            continue;
        }
        global_ai_metrics().inc_inflight();
        let _key_guard = KeyInflightGuard {
            ledger: &listener.ledger,
            key_idx,
        };

        if let Err(err) = listener.ledger.check_quota(core_lane, key_idx, now_unix) {
            if matches!(err, OpenAiErrorKind::QuotaStoreUnavailable) {
                global_ai_metrics().inc_quota_store_fail_closed();
            } else {
                global_ai_metrics().inc_quota_rejected();
            }
            if write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            shrink_scratch(&mut body_buf);
            continue;
        }

        let forward_body: &[u8] = if endpoint_kind.needs_stream_options_usage()
            && ensure_include_usage(&body_buf, &scan, &mut inject_buf)
        {
            &inject_buf
        } else {
            &body_buf
        };

        let upstream_res = forward_to_llm(
            &mut stream,
            &mut read_buf,
            upstream,
            scan.prefix_hash,
            &path_buf[..path_len],
            forward_body,
            endpoint_kind,
            keep_alive,
            &listener.ledger,
            core_lane,
            key_idx,
            now_unix,
            &mut hdr_buf,
            &mut resp_buf,
            &mut plain_buf,
        )
        .await;

        shrink_scratch(&mut body_buf);
        shrink_scratch(&mut inject_buf);
        shrink_scratch(&mut resp_buf);
        shrink_scratch(&mut plain_buf);
        if read_buf.is_empty() && read_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
            read_buf.shrink_to(SCRATCH_IDLE_CAP);
        }

        match upstream_res {
            Ok(can_keep_alive) => {
                if !can_keep_alive || !keep_alive {
                    return;
                }
            }
            Err(UpstreamForwardErr::BeforeHeaders(err)) => {
                if matches!(err, OpenAiErrorKind::ModelUnavailable) {
                    global_ai_metrics().inc_model_unavailable();
                }
                if write_openai_error(&mut stream, &mut hdr_buf, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
            }
            Err(UpstreamForwardErr::MidStreamIo) => return,
        }
    }
}

enum UpstreamForwardErr {
    BeforeHeaders(OpenAiErrorKind),
    MidStreamIo,
}

async fn wait_downstream_eof<D: AsyncRead + Unpin>(downstream: &mut D, read_buf: &mut Vec<u8>) {
    let mut peek = [0u8; 64];
    loop {
        match downstream.read(&mut peek).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if read_buf.len() + n <= MAX_HEADER_BYTES {
                    read_buf.extend_from_slice(&peek[..n]);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn forward_to_llm<S: AsyncRead + AsyncWrite + Unpin>(
    downstream: &mut S,
    downstream_read_buf: &mut Vec<u8>,
    upstream: &AiUpstream,
    prefix_hash: u64,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    keep_alive: bool,
    ledger: &AiQuotaLedger,
    core_lane: usize,
    key_idx: u32,
    now_unix: u64,
    hdr_buf: &mut Vec<u8>,
    resp_buf: &mut Vec<u8>,
    plain_buf: &mut Vec<u8>,
) -> Result<bool, UpstreamForwardErr> {
    let mut lease = upstream
        .acquire(prefix_hash)
        .await
        .map_err(UpstreamForwardErr::BeforeHeaders)?;

    let start = Instant::now();
    hdr_buf.clear();
    hdr_buf.extend_from_slice(b"POST ");
    if !upstream.base_path.is_empty() {
        hdr_buf.extend_from_slice(upstream.base_path.as_bytes());
    }
    hdr_buf.extend_from_slice(req_path);
    hdr_buf.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    hdr_buf.extend_from_slice(upstream.host_header.as_bytes());
    hdr_buf.extend_from_slice(b"\r\nContent-Type: application/json\r\nAccept: ");
    if endpoint_kind.requires_streaming() {
        hdr_buf.extend_from_slice(b"text/event-stream");
    } else {
        hdr_buf.extend_from_slice(b"application/json");
    }
    if let Some(key) = upstream.provider_api_key() {
        hdr_buf.extend_from_slice(b"\r\nAuthorization: Bearer ");
        hdr_buf.extend_from_slice(key);
    }
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(b"\r\nContent-Length: ");
    hdr_buf.extend_from_slice(ibuf.format(body.len()).as_bytes());
    hdr_buf.extend_from_slice(b"\r\nConnection: keep-alive\r\n\r\n");

    let mut tmp = [0u8; 16384];
    let header_end = loop {
        resp_buf.clear();
        let write_ok = {
            let mut slices = [IoSlice::new(hdr_buf), IoSlice::new(body)];
            write_vectored_all(&mut *lease, &mut slices).await.is_ok()
                && lease.flush().await.is_ok()
        };
        if !write_ok {
            if lease.is_reused {
                lease
                    .reconnect_fresh()
                    .await
                    .map_err(UpstreamForwardErr::BeforeHeaders)?;
                continue;
            }
            lease.mark_endpoint_unhealthy();
            return Err(UpstreamForwardErr::BeforeHeaders(
                OpenAiErrorKind::UpstreamBadGateway,
            ));
        }

        let mut stale_eof = false;
        let found_end = loop {
            if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break Some(pos + 4);
            }
            if resp_buf.len() > MAX_HEADER_BYTES {
                lease.mark_closed();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamBadGateway,
                ));
            }
            let read_res = tokio::select! {
                biased;
                res = tokio::time::timeout(upstream.ttft_timeout, lease.read(&mut tmp)) => res,
                _ = wait_downstream_eof(downstream, downstream_read_buf) => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            };
            let n = match read_res {
                Ok(Ok(n)) => n,
                Ok(Err(_)) => {
                    if lease.is_reused && resp_buf.is_empty() {
                        stale_eof = true;
                        break None;
                    }
                    lease.mark_endpoint_unhealthy();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                Err(_) => {
                    lease.mark_endpoint_unhealthy();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamTimeout,
                    ));
                }
            };
            if n == 0 {
                if lease.is_reused && resp_buf.is_empty() {
                    stale_eof = true;
                    break None;
                }
                lease.mark_endpoint_unhealthy();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamBadGateway,
                ));
            }
            resp_buf.extend_from_slice(&tmp[..n]);
        };

        if stale_eof {
            lease
                .reconnect_fresh()
                .await
                .map_err(UpstreamForwardErr::BeforeHeaders)?;
            continue;
        }
        break found_end.expect("header_end must be set");
    };

    let ttft_ms = start.elapsed().as_millis() as u64;
    let head = &resp_buf[..header_end];
    let status = parse_status_code(head).unwrap_or(502);
    let is_chunked = header_has_chunked(head);
    let upstream_close = header_has_close(head);
    let content_length = parse_content_length(head);
    if upstream_close || (!is_chunked && content_length.is_none()) {
        lease.mark_closed();
    }

    if endpoint_kind == AiEndpointKind::Embeddings {
        plain_buf.clear();
        let initial = &resp_buf[header_end..];
        if is_chunked {
            let mut decoder = StreamChunkDecoder::new();
            decoder.push(initial, plain_buf);
            while !decoder.done {
                let n = lease.read(&mut tmp).await.map_err(|_| {
                    lease.mark_closed();
                    UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
                })?;
                if n == 0 {
                    lease.mark_closed();
                    break;
                }
                if plain_buf.len() + n > MAX_EMBEDDING_RESP_BYTES {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                decoder.push(&tmp[..n], plain_buf);
            }
        } else {
            plain_buf.extend_from_slice(initial);
            let target = content_length.unwrap_or(MAX_EMBEDDING_RESP_BYTES);
            while plain_buf.len() < target {
                let n = lease.read(&mut tmp).await.map_err(|_| {
                    lease.mark_closed();
                    UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
                })?;
                if n == 0 {
                    lease.mark_closed();
                    break;
                }
                if plain_buf.len() + n > MAX_EMBEDDING_RESP_BYTES {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                plain_buf.extend_from_slice(&tmp[..n]);
            }
        }

        if status == 200 {
            let Some(usage) = scan_usage(plain_buf) else {
                global_ai_metrics().inc_missing_usage();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamMissingUsage,
                ));
            };
            global_ai_metrics().add_tokens(usage.input_tokens, usage.output_tokens);
            global_ai_metrics().observe_ttft_ms(ttft_ms);
            ledger.charge_tokens(core_lane, key_idx, usage.total_tokens, now_unix);
        }

        global_ai_metrics().record_request(status);
        hdr_buf.clear();
        hdr_buf.extend_from_slice(b"HTTP/1.1 ");
        hdr_buf.extend_from_slice(ibuf.format(status).as_bytes());
        hdr_buf.extend_from_slice(b" ");
        hdr_buf.extend_from_slice(reason_phrase(status));
        hdr_buf.extend_from_slice(b"\r\nContent-Type: application/json\r\nContent-Length: ");
        hdr_buf.extend_from_slice(ibuf.format(plain_buf.len()).as_bytes());
        hdr_buf.extend_from_slice(if keep_alive {
            b"\r\nConnection: keep-alive\r\n\r\n"
        } else {
            b"\r\nConnection: close\r\n\r\n"
        });
        let mut slices = [IoSlice::new(hdr_buf), IoSlice::new(plain_buf)];
        write_vectored_all(downstream, &mut slices)
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
        downstream
            .flush()
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
        return Ok(keep_alive);
    }

    global_ai_metrics().record_request(status);
    if status == 200 {
        global_ai_metrics().observe_ttft_ms(ttft_ms);
    }

    hdr_buf.clear();
    hdr_buf.extend_from_slice(b"HTTP/1.1 ");
    hdr_buf.extend_from_slice(ibuf.format(status).as_bytes());
    hdr_buf.extend_from_slice(b" ");
    hdr_buf.extend_from_slice(reason_phrase(status));
    if status == 200 {
        hdr_buf.extend_from_slice(
            b"\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: ",
        );
    } else {
        hdr_buf.extend_from_slice(
            b"\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: ",
        );
    }
    hdr_buf.extend_from_slice(if keep_alive {
        b"keep-alive\r\n\r\n"
    } else {
        b"close\r\n\r\n"
    });

    let mut scanner = SseUsageScanner::new();
    let initial = &resp_buf[header_end..];
    let mut term_sent = false;

    if is_chunked {
        let mut decoder = StreamChunkDecoder::new();
        plain_buf.clear();
        decoder.push(initial, plain_buf);
        if !plain_buf.is_empty() || decoder.done {
            if !plain_buf.is_empty() {
                scanner.feed(plain_buf);
            }
            if write_http_chunk_ex(downstream, Some(hdr_buf), plain_buf, decoder.done)
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
            term_sent = decoder.done;
            plain_buf.clear();
        } else if downstream.write_all(hdr_buf).await.is_err() {
            lease.mark_closed();
            return Err(UpstreamForwardErr::MidStreamIo);
        }
        while !decoder.done {
            let n = tokio::select! {
                biased;
                res = lease.read(&mut tmp) => match res {
                    Ok(n) => n,
                    Err(_) => {
                        lease.mark_closed();
                        return Err(UpstreamForwardErr::MidStreamIo);
                    }
                },
                _ = wait_downstream_eof(downstream, downstream_read_buf) => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            };
            if n == 0 {
                lease.mark_closed();
                break;
            }
            decoder.push(&tmp[..n], plain_buf);
            if !plain_buf.is_empty() || decoder.done {
                if !plain_buf.is_empty() {
                    scanner.feed(plain_buf);
                }
                if write_http_chunk_ex(downstream, None, plain_buf, decoder.done)
                    .await
                    .is_err()
                {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
                if decoder.done {
                    term_sent = true;
                }
                plain_buf.clear();
            }
        }
    } else {
        let mut rem = content_length.unwrap_or(usize::MAX);
        if !initial.is_empty() {
            let take = initial.len().min(rem);
            scanner.feed(&initial[..take]);
            rem = rem.saturating_sub(take);
            let done_now = rem == 0;
            if write_http_chunk_ex(downstream, Some(hdr_buf), &initial[..take], done_now)
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
            term_sent = done_now;
        } else if downstream.write_all(hdr_buf).await.is_err() {
            lease.mark_closed();
            return Err(UpstreamForwardErr::MidStreamIo);
        }
        while rem > 0 {
            let to_read = tmp.len().min(rem);
            let n = tokio::select! {
                biased;
                res = lease.read(&mut tmp[..to_read]) => match res {
                    Ok(n) => n,
                    Err(_) => {
                        lease.mark_closed();
                        return Err(UpstreamForwardErr::MidStreamIo);
                    }
                },
                _ = wait_downstream_eof(downstream, downstream_read_buf) => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            };
            if n == 0 {
                lease.mark_closed();
                break;
            }
            scanner.feed(&tmp[..n]);
            rem = rem.saturating_sub(n);
            let done_now = rem == 0;
            if write_http_chunk_ex(downstream, None, &tmp[..n], done_now)
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
            if done_now {
                term_sent = true;
            }
        }
    }

    if !term_sent {
        downstream
            .write_all(b"0\r\n\r\n")
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
        downstream
            .flush()
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
    }

    if status == 200 {
        if let Some(usage) = scanner.finish() {
            global_ai_metrics().add_tokens(usage.input_tokens, usage.output_tokens);
            let total_ms = start.elapsed().as_millis() as u64;
            if let Some(tpot) = total_ms
                .saturating_sub(ttft_ms)
                .checked_div(usage.output_tokens)
            {
                global_ai_metrics().observe_tpot_ms(tpot);
            }
            ledger.charge_tokens(core_lane, key_idx, usage.total_tokens, now_unix);
        } else {
            global_ai_metrics().inc_missing_usage();
            tracing::warn!(
                upstream = %upstream.id,
                "Upstream LLM SSE stream completed without OpenAI usage object"
            );
        }
    }

    Ok(keep_alive)
}

async fn write_http_chunk_ex<D: AsyncWrite + Unpin>(
    downstream: &mut D,
    prefix: Option<&[u8]>,
    data: &[u8],
    finish: bool,
) -> std::io::Result<()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let pref = prefix.unwrap_or(&[]);
    if data.is_empty() {
        let tail: &[u8] = if finish { b"0\r\n\r\n" } else { b"" };
        let mut slices = [IoSlice::new(pref), IoSlice::new(tail)];
        write_vectored_all(downstream, &mut slices).await?;
        return downstream.flush().await;
    }
    let mut hdr = [0u8; 20];
    let mut n = data.len();
    let mut pos = 18usize;
    hdr[18] = b'\r';
    hdr[19] = b'\n';
    while n > 0 {
        pos -= 1;
        hdr[pos] = HEX[n & 0xf];
        n >>= 4;
    }
    let tail: &[u8] = if finish { b"\r\n0\r\n\r\n" } else { b"\r\n" };
    let mut slices = [
        IoSlice::new(pref),
        IoSlice::new(&hdr[pos..]),
        IoSlice::new(data),
        IoSlice::new(tail),
    ];
    write_vectored_all(downstream, &mut slices).await?;
    downstream.flush().await
}

fn parse_status_code(head: &[u8]) -> Option<u16> {
    let line = head.split(|&b| b == b'\n').next()?;
    let mut parts = line.split(|&b| b == b' ');
    let _ver = parts.next()?;
    let code = parts.next()?;
    std::str::from_utf8(code).ok()?.trim().parse::<u16>().ok()
}

fn header_has_chunked(head: &[u8]) -> bool {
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

fn header_has_close(head: &[u8]) -> bool {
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

fn parse_content_length(head: &[u8]) -> Option<usize> {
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

struct StreamChunkDecoder {
    state: ChunkState,
    line_buf: Vec<u8>,
    done: bool,
}

impl StreamChunkDecoder {
    fn new() -> Self {
        Self {
            state: ChunkState::SizeLine,
            line_buf: Vec::with_capacity(32),
            done: false,
        }
    }

    fn push(&mut self, mut src: &[u8], out: &mut Vec<u8>) {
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
