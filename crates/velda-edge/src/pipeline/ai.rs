use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use velda_ai::auth::extract_bearer;
use velda_ai::error::OpenAiErrorKind;
use velda_ai::metrics::global_ai_metrics;
use velda_ai::quota::{AdmitOutcome, AiQuotaLedger, WindowKind, bucket_for};
use velda_ai::router::AiListenerRouter;
use velda_ai::scanner::{
    AiEndpointKind, SseUsageScanner, ensure_include_usage, match_openai_path, scan_openai_request,
    scan_usage,
};
use velda_sock::Connection;

use crate::runtime::SharedRuntime;
use crate::runtime::ai::{AiGatewayRuntime, AiListenerRuntime, LlmUpstreamMeta};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_EMBEDDING_RESP_BYTES: usize = 16 * 1024 * 1024;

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

struct EndpointInflightGuard<'a> {
    router: &'a AiListenerRouter,
    upstream_idx: u16,
    ep_idx: usize,
}

impl Drop for EndpointInflightGuard<'_> {
    fn drop(&mut self) {
        if let Some(pool) = self.router.upstream(self.upstream_idx) {
            pool.release_endpoint(self.ep_idx);
        }
    }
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
    err: OpenAiErrorKind,
    keep_alive: bool,
) -> std::io::Result<()> {
    let status = err.status_code();
    global_ai_metrics().record_request(status);
    let body = err.body_json();
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let mut hdr = Vec::with_capacity(192 + body.len());
    hdr.extend_from_slice(b"HTTP/1.1 ");
    let mut ibuf = itoa::Buffer::new();
    hdr.extend_from_slice(ibuf.format(status).as_bytes());
    hdr.extend_from_slice(b" ");
    hdr.extend_from_slice(reason_phrase(status));
    hdr.extend_from_slice(b"\r\nContent-Type: application/json\r\nContent-Length: ");
    hdr.extend_from_slice(ibuf.format(body.len()).as_bytes());
    hdr.extend_from_slice(b"\r\nConnection: ");
    hdr.extend_from_slice(conn.as_bytes());
    hdr.extend_from_slice(b"\r\n\r\n");
    hdr.extend_from_slice(body);
    stream.write_all(&hdr).await?;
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
    ai_rt: &AiGatewayRuntime,
    listener: &AiListenerRuntime,
    key_idx: u32,
    keep_alive: bool,
) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(512);
    body.extend_from_slice(b"{\"object\":\"list\",\"data\":[");
    let mut first = true;
    for (model_bytes, _) in listener.router.mappings() {
        if !ai_rt.keys.is_model_allowed(key_idx, model_bytes) {
            continue;
        }
        if !first {
            body.push(b',');
        }
        first = false;
        body.extend_from_slice(b"{\"id\":\"");
        body.extend_from_slice(model_bytes);
        body.extend_from_slice(
            b"\",\"object\":\"model\",\"created\":0,\"owned_by\":\"velda-edge\"}",
        );
    }
    body.extend_from_slice(b"]}");

    global_ai_metrics().record_request(200);
    let mut hdr = Vec::with_capacity(160 + body.len());
    let mut ibuf = itoa::Buffer::new();
    hdr.extend_from_slice(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ");
    hdr.extend_from_slice(ibuf.format(body.len()).as_bytes());
    hdr.extend_from_slice(if keep_alive {
        b"\r\nConnection: keep-alive\r\n\r\n"
    } else {
        b"\r\nConnection: close\r\n\r\n"
    });
    hdr.extend_from_slice(&body);
    stream.write_all(&hdr).await?;
    stream.flush().await
}

struct ParsedHttpReq {
    method: Vec<u8>,
    path: Vec<u8>,
    auth_header: Option<Vec<u8>>,
    content_length: Option<usize>,
    chunked: bool,
    keep_alive: bool,
}

async fn read_http_head<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    idle_timeout: Duration,
) -> Result<Option<(ParsedHttpReq, usize)>, OpenAiErrorKind> {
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

    let head_bytes = &buf[..header_end - 4];
    let mut lines = head_bytes.split(|&b| b == b'\n');
    let Some(req_line_raw) = lines.next() else {
        return Err(OpenAiErrorKind::InvalidJson);
    };
    let req_line = req_line_raw.strip_suffix(b"\r").unwrap_or(req_line_raw);
    let mut parts = req_line.splitn(3, |&b| b == b' ');
    let Some(method) = parts.next() else {
        return Err(OpenAiErrorKind::InvalidJson);
    };
    let Some(path) = parts.next() else {
        return Err(OpenAiErrorKind::InvalidJson);
    };
    let version = parts.next().unwrap_or(b"HTTP/1.1");
    let mut keep_alive = !version.eq_ignore_ascii_case(b"HTTP/1.0");
    let mut auth_header = None;
    let mut content_length = None;
    let mut chunked = false;

    for raw_line in lines {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = &line[..colon];
        let mut val = &line[colon + 1..];
        while let Some(&b) = val.first() {
            if b == b' ' || b == b'\t' {
                val = &val[1..];
            } else {
                break;
            }
        }
        if name.eq_ignore_ascii_case(b"authorization") {
            auth_header = Some(val.to_vec());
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

    Ok(Some((
        ParsedHttpReq {
            method: method.to_vec(),
            path: path.to_vec(),
            auth_header,
            content_length,
            chunked,
            keep_alive,
        },
        header_end,
    )))
}

async fn read_bounded_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    read_buf: &mut Vec<u8>,
    req: &ParsedHttpReq,
    max_body_bytes: usize,
    out: &mut Vec<u8>,
) -> Result<(), OpenAiErrorKind> {
    out.clear();
    if req.chunked {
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

    let cl = req.content_length.unwrap_or(0);
    if cl > max_body_bytes {
        return Err(OpenAiErrorKind::PayloadTooLarge);
    }
    if cl == 0 {
        return Ok(());
    }
    out.reserve(cl);
    let take_now = cl.min(read_buf.len());
    out.extend_from_slice(&read_buf[..take_now]);
    read_buf.drain(..take_now);
    let mut rem = cl - take_now;
    let mut tmp = [0u8; 8192];
    while rem > 0 {
        let to_read = rem.min(tmp.len());
        let n = stream
            .read(&mut tmp[..to_read])
            .await
            .map_err(|_| OpenAiErrorKind::InvalidJson)?;
        if n == 0 {
            return Err(OpenAiErrorKind::InvalidJson);
        }
        out.extend_from_slice(&tmp[..n]);
        rem -= n;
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
    let mut read_buf = Vec::with_capacity(8192);
    let mut body_buf = Vec::with_capacity(4096);
    let mut inject_buf = Vec::with_capacity(4096);

    loop {
        let rt = shared_runtime.load();
        let ai_rt = Arc::clone(&rt.ai);
        let Some(listener) = ai_rt.listener(listener_hash).cloned() else {
            let _ = write_openai_error(&mut stream, OpenAiErrorKind::ModelUnavailable, false).await;
            return;
        };
        drop(rt);

        let idle_timeout = listener.idle_timeout.max(default_idle);
        let max_body = listener.max_body_bytes.min(default_max_body).max(1024);

        let (req, header_end) = match read_http_head(&mut stream, &mut read_buf, idle_timeout).await
        {
            Ok(Some(v)) => v,
            Ok(None) => return,
            Err(err) => {
                let _ = write_openai_error(&mut stream, err, false).await;
                return;
            }
        };
        read_buf.drain(..header_end);
        let keep_alive = req.keep_alive;

        let endpoint_kind = match match_openai_path(&req.method, &req.path) {
            Ok(k) => k,
            Err(err) => {
                let _ =
                    read_bounded_body(&mut stream, &mut read_buf, &req, max_body, &mut body_buf)
                        .await;
                let _ = write_openai_error(&mut stream, err, keep_alive).await;
                if !keep_alive {
                    return;
                }
                continue;
            }
        };

        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let Some(token) = req.auth_header.as_deref().and_then(extract_bearer) else {
            let _ = write_openai_error(&mut stream, OpenAiErrorKind::Unauthorized, false).await;
            return;
        };
        let key_idx = match ai_rt.keys.authenticate(token, now_unix) {
            Ok(idx) => idx,
            Err(err) => {
                let _ = write_openai_error(&mut stream, err, false).await;
                return;
            }
        };

        if endpoint_kind == AiEndpointKind::ListModels {
            if write_models_list(&mut stream, &ai_rt, &listener, key_idx, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        if let Err(err) =
            read_bounded_body(&mut stream, &mut read_buf, &req, max_body, &mut body_buf).await
        {
            let _ = write_openai_error(&mut stream, err, false).await;
            return;
        }

        let scan = match scan_openai_request(&body_buf) {
            Ok(s) => s,
            Err(err) => {
                if write_openai_error(&mut stream, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
                continue;
            }
        };

        if scan.model.is_empty() {
            if write_openai_error(&mut stream, OpenAiErrorKind::MissingModel, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        if endpoint_kind.requires_streaming() && scan.stream != Some(true) {
            if write_openai_error(&mut stream, OpenAiErrorKind::StreamingRequired, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        if !ai_rt.keys.is_model_allowed(key_idx, scan.model) {
            if write_openai_error(&mut stream, OpenAiErrorKind::ModelNotAllowed, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        let upstream_idx = match listener.router.resolve_model(scan.model) {
            Ok(u) => u,
            Err(err) => {
                if write_openai_error(&mut stream, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
                continue;
            }
        };

        if let Err(err) = ai_rt.ledger.try_acquire_inflight(key_idx) {
            global_ai_metrics().inc_quota_rejected();
            if write_openai_error(&mut stream, err, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }
        global_ai_metrics().inc_inflight();
        let _key_guard = KeyInflightGuard {
            ledger: &ai_rt.ledger,
            key_idx,
        };

        if let Err(err) = ensure_quota_admitted(&ai_rt, &listener, key_idx, now_unix).await {
            if matches!(err, OpenAiErrorKind::QuotaStoreUnavailable) {
                global_ai_metrics().inc_quota_store_fail_closed();
            } else {
                global_ai_metrics().inc_quota_rejected();
            }
            if write_openai_error(&mut stream, err, keep_alive)
                .await
                .is_err()
                || !keep_alive
            {
                return;
            }
            continue;
        }

        let ep_idx = match listener
            .router
            .select_endpoint(upstream_idx, scan.prefix_hash)
        {
            Ok(idx) => idx,
            Err(err) => {
                global_ai_metrics().inc_model_unavailable();
                if write_openai_error(&mut stream, err, keep_alive)
                    .await
                    .is_err()
                    || !keep_alive
                {
                    return;
                }
                continue;
            }
        };
        let _ep_guard = EndpointInflightGuard {
            router: &listener.router,
            upstream_idx,
            ep_idx,
        };

        let Some(pool) = listener.router.upstream(upstream_idx) else {
            let _ = write_openai_error(&mut stream, OpenAiErrorKind::ModelUnavailable, keep_alive)
                .await;
            continue;
        };
        let ep_addr = pool.endpoints[ep_idx].addr;
        let meta = &listener.upstream_meta[upstream_idx as usize];

        let forward_body: &[u8] = if endpoint_kind.needs_stream_options_usage()
            && ensure_include_usage(&body_buf, &scan, &mut inject_buf)
        {
            &inject_buf
        } else {
            &body_buf
        };

        let upstream_res = forward_to_llm(
            &mut stream,
            ep_addr,
            meta,
            &req.path,
            forward_body,
            endpoint_kind,
            keep_alive,
            &ai_rt,
            key_idx,
            now_unix,
        )
        .await;

        match upstream_res {
            Ok(can_keep_alive) => {
                if !can_keep_alive || !keep_alive {
                    return;
                }
            }
            Err(UpstreamForwardErr::BeforeHeaders(err)) => {
                if matches!(
                    err,
                    OpenAiErrorKind::UpstreamBadGateway | OpenAiErrorKind::UpstreamTimeout
                ) {
                    pool.endpoints[ep_idx].set_healthy(false);
                }
                if write_openai_error(&mut stream, err, keep_alive)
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

async fn ensure_quota_admitted(
    ai_rt: &AiGatewayRuntime,
    listener: &AiListenerRuntime,
    key_idx: u32,
    now_unix: u64,
) -> Result<(), OpenAiErrorKind> {
    match ai_rt.ledger.check_quota(key_idx, now_unix)? {
        AdmitOutcome::Admitted => Ok(()),
        AdmitOutcome::NeedsSync { sync_5h, sync_7d } => {
            let Some(entry) = ai_rt.keys.entry(key_idx) else {
                return Err(OpenAiErrorKind::Unauthorized);
            };
            if sync_5h {
                let b5 = bucket_for(now_unix, WindowKind::FiveHour);
                let pending = ai_rt
                    .ledger
                    .take_pending_delta(key_idx, WindowKind::FiveHour);
                match listener
                    .quota_store
                    .sync_delta(&entry.id, WindowKind::FiveHour, b5, pending)
                    .await
                {
                    Ok(used) => {
                        ai_rt
                            .ledger
                            .apply_etp_sync(key_idx, WindowKind::FiveHour, b5, used)
                    }
                    Err(_) => {
                        ai_rt
                            .ledger
                            .mark_etp_failure(key_idx, WindowKind::FiveHour, pending);
                        return Err(OpenAiErrorKind::QuotaStoreUnavailable);
                    }
                }
            }
            if sync_7d {
                let b7 = bucket_for(now_unix, WindowKind::SevenDay);
                let pending = ai_rt
                    .ledger
                    .take_pending_delta(key_idx, WindowKind::SevenDay);
                match listener
                    .quota_store
                    .sync_delta(&entry.id, WindowKind::SevenDay, b7, pending)
                    .await
                {
                    Ok(used) => {
                        ai_rt
                            .ledger
                            .apply_etp_sync(key_idx, WindowKind::SevenDay, b7, used)
                    }
                    Err(_) => {
                        ai_rt
                            .ledger
                            .mark_etp_failure(key_idx, WindowKind::SevenDay, pending);
                        return Err(OpenAiErrorKind::QuotaStoreUnavailable);
                    }
                }
            }
            match ai_rt.ledger.check_quota(key_idx, now_unix)? {
                AdmitOutcome::Admitted => Ok(()),
                AdmitOutcome::NeedsSync { .. } => Err(OpenAiErrorKind::QuotaStoreUnavailable),
            }
        }
    }
}

enum UpstreamForwardErr {
    BeforeHeaders(OpenAiErrorKind),
    MidStreamIo,
}

#[allow(clippy::too_many_arguments)]
async fn forward_to_llm<S: AsyncWrite + Unpin>(
    downstream: &mut S,
    ep_addr: std::net::SocketAddr,
    meta: &LlmUpstreamMeta,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    keep_alive: bool,
    ai_rt: &AiGatewayRuntime,
    key_idx: u32,
    now_unix: u64,
) -> Result<bool, UpstreamForwardErr> {
    let tcp = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(ep_addr))
        .await
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamTimeout))?
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway))?;
    let _ = tcp.set_nodelay(true);

    if meta.tls_enabled {
        let Some(ref tls_client) = meta.tls_client else {
            return Err(UpstreamForwardErr::BeforeHeaders(
                OpenAiErrorKind::UpstreamBadGateway,
            ));
        };
        let tls_stream = tokio::time::timeout(
            Duration::from_secs(5),
            tls_client.connect(&meta.tls_sni, tcp),
        )
        .await
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamTimeout))?
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway))?;
        drive_upstream_http1(
            downstream,
            tls_stream,
            meta,
            req_path,
            body,
            endpoint_kind,
            keep_alive,
            ai_rt,
            key_idx,
            now_unix,
        )
        .await
    } else {
        drive_upstream_http1(
            downstream,
            tcp,
            meta,
            req_path,
            body,
            endpoint_kind,
            keep_alive,
            ai_rt,
            key_idx,
            now_unix,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive_upstream_http1<D, U>(
    downstream: &mut D,
    mut upstream: U,
    meta: &LlmUpstreamMeta,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    keep_alive: bool,
    ai_rt: &AiGatewayRuntime,
    key_idx: u32,
    now_unix: u64,
) -> Result<bool, UpstreamForwardErr>
where
    D: AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let start = Instant::now();
    let mut out = Vec::with_capacity(256 + body.len());
    out.extend_from_slice(b"POST ");
    if !meta.base_path.is_empty() {
        out.extend_from_slice(meta.base_path.as_bytes());
    }
    out.extend_from_slice(req_path);
    out.extend_from_slice(b" HTTP/1.1\r\nHost: ");
    out.extend_from_slice(meta.host_header.as_bytes());
    out.extend_from_slice(b"\r\nContent-Type: application/json\r\nAccept: ");
    if endpoint_kind.requires_streaming() {
        out.extend_from_slice(b"text/event-stream");
    } else {
        out.extend_from_slice(b"application/json");
    }
    if let Some(key) = meta.provider_api_key() {
        out.extend_from_slice(b"\r\nAuthorization: Bearer ");
        out.extend_from_slice(key);
    }
    let mut ibuf = itoa::Buffer::new();
    out.extend_from_slice(b"\r\nContent-Length: ");
    out.extend_from_slice(ibuf.format(body.len()).as_bytes());
    out.extend_from_slice(b"\r\nConnection: close\r\n\r\n");
    out.extend_from_slice(body);

    upstream
        .write_all(&out)
        .await
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway))?;
    upstream
        .flush()
        .await
        .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway))?;

    let mut resp_buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if resp_buf.len() > MAX_HEADER_BYTES {
            return Err(UpstreamForwardErr::BeforeHeaders(
                OpenAiErrorKind::UpstreamBadGateway,
            ));
        }
        let n = tokio::time::timeout(meta.ttft_timeout, upstream.read(&mut tmp))
            .await
            .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamTimeout))?
            .map_err(|_| UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway))?;
        if n == 0 {
            return Err(UpstreamForwardErr::BeforeHeaders(
                OpenAiErrorKind::UpstreamBadGateway,
            ));
        }
        resp_buf.extend_from_slice(&tmp[..n]);
    };

    let ttft_ms = start.elapsed().as_millis() as u64;
    let head = &resp_buf[..header_end];
    let status = parse_status_code(head).unwrap_or(502);
    let is_chunked = header_has_chunked(head);
    let content_length = parse_content_length(head);

    if endpoint_kind == AiEndpointKind::Embeddings {
        let mut full_body = Vec::with_capacity(content_length.unwrap_or(2048));
        let initial = &resp_buf[header_end..];
        if is_chunked {
            let mut raw = initial.to_vec();
            loop {
                let n = upstream.read(&mut tmp).await.map_err(|_| {
                    UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
                })?;
                if n == 0 {
                    break;
                }
                if raw.len() + n > MAX_EMBEDDING_RESP_BYTES {
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                raw.extend_from_slice(&tmp[..n]);
            }
            decode_chunked_into(&raw, &mut full_body);
        } else {
            full_body.extend_from_slice(initial);
            let target = content_length.unwrap_or(MAX_EMBEDDING_RESP_BYTES);
            while full_body.len() < target {
                let n = upstream.read(&mut tmp).await.map_err(|_| {
                    UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
                })?;
                if n == 0 {
                    break;
                }
                if full_body.len() + n > MAX_EMBEDDING_RESP_BYTES {
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                full_body.extend_from_slice(&tmp[..n]);
            }
        }

        if status == 200 {
            let Some(usage) = scan_usage(&full_body) else {
                global_ai_metrics().inc_missing_usage();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamMissingUsage,
                ));
            };
            global_ai_metrics().add_tokens(usage.input_tokens, usage.output_tokens);
            global_ai_metrics().observe_ttft_ms(ttft_ms);
            ai_rt
                .ledger
                .charge_tokens(key_idx, usage.total_tokens, now_unix);
        }

        global_ai_metrics().record_request(status);
        let mut hdr = Vec::with_capacity(192 + full_body.len());
        hdr.extend_from_slice(b"HTTP/1.1 ");
        hdr.extend_from_slice(ibuf.format(status).as_bytes());
        hdr.extend_from_slice(b" ");
        hdr.extend_from_slice(reason_phrase(status));
        hdr.extend_from_slice(b"\r\nContent-Type: application/json\r\nContent-Length: ");
        hdr.extend_from_slice(ibuf.format(full_body.len()).as_bytes());
        hdr.extend_from_slice(if keep_alive {
            b"\r\nConnection: keep-alive\r\n\r\n"
        } else {
            b"\r\nConnection: close\r\n\r\n"
        });
        hdr.extend_from_slice(&full_body);
        downstream
            .write_all(&hdr)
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

    let mut down_hdr = Vec::with_capacity(256);
    down_hdr.extend_from_slice(b"HTTP/1.1 ");
    down_hdr.extend_from_slice(ibuf.format(status).as_bytes());
    down_hdr.extend_from_slice(b" ");
    down_hdr.extend_from_slice(reason_phrase(status));
    if status == 200 {
        down_hdr.extend_from_slice(
            b"\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        );
    } else {
        down_hdr.extend_from_slice(
            b"\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        );
    }
    downstream
        .write_all(&down_hdr)
        .await
        .map_err(|_| UpstreamForwardErr::MidStreamIo)?;

    let mut scanner = SseUsageScanner::new();
    let initial = &resp_buf[header_end..];
    if is_chunked {
        let mut decoder = StreamChunkDecoder::new();
        let mut plain = Vec::with_capacity(8192);
        decoder.push(initial, &mut plain);
        if !plain.is_empty() {
            scanner.feed(&plain);
            write_http_chunk(downstream, &plain)
                .await
                .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
            plain.clear();
        }
        while !decoder.done {
            let n = upstream
                .read(&mut tmp)
                .await
                .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
            if n == 0 {
                break;
            }
            decoder.push(&tmp[..n], &mut plain);
            if !plain.is_empty() {
                scanner.feed(&plain);
                write_http_chunk(downstream, &plain)
                    .await
                    .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
                plain.clear();
            }
        }
    } else {
        let mut rem = content_length.unwrap_or(usize::MAX);
        if !initial.is_empty() {
            let take = initial.len().min(rem);
            scanner.feed(&initial[..take]);
            write_http_chunk(downstream, &initial[..take])
                .await
                .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
            rem = rem.saturating_sub(take);
        }
        while rem > 0 {
            let to_read = tmp.len().min(rem);
            let n = upstream
                .read(&mut tmp[..to_read])
                .await
                .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
            if n == 0 {
                break;
            }
            scanner.feed(&tmp[..n]);
            write_http_chunk(downstream, &tmp[..n])
                .await
                .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
            rem = rem.saturating_sub(n);
        }
    }

    downstream
        .write_all(b"0\r\n\r\n")
        .await
        .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
    downstream
        .flush()
        .await
        .map_err(|_| UpstreamForwardErr::MidStreamIo)?;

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
            ai_rt
                .ledger
                .charge_tokens(key_idx, usage.total_tokens, now_unix);
        } else {
            global_ai_metrics().inc_missing_usage();
            tracing::warn!(
                upstream = %meta.id,
                "Upstream LLM SSE stream completed without OpenAI usage object"
            );
        }
    }

    Ok(false)
}

async fn write_http_chunk<D: AsyncWrite + Unpin>(
    downstream: &mut D,
    data: &[u8],
) -> std::io::Result<()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hdr = [0u8; 20];
    let mut n = data.len();
    let mut pos = 18usize;
    hdr[18] = b'\r';
    hdr[19] = b'\n';
    if n == 0 {
        pos -= 1;
        hdr[pos] = b'0';
    } else {
        while n > 0 {
            pos -= 1;
            hdr[pos] = HEX[n & 0xf];
            n >>= 4;
        }
    }
    downstream.write_all(&hdr[pos..]).await?;
    downstream.write_all(data).await?;
    downstream.write_all(b"\r\n").await?;
    downstream.flush().await
}

fn parse_status_code(head: &[u8]) -> Option<u16> {
    let first_line = head.split(|&b| b == b'\n').next()?;
    let mut parts = first_line.split(|&b| b == b' ');
    let _ver = parts.next()?;
    let code = parts.next()?;
    std::str::from_utf8(code).ok()?.trim().parse::<u16>().ok()
}

fn header_has_chunked(head: &[u8]) -> bool {
    for line in head.split(|&b| b == b'\n').skip(1) {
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

fn parse_content_length(head: &[u8]) -> Option<usize> {
    for line in head.split(|&b| b == b'\n').skip(1) {
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        if line[..colon].eq_ignore_ascii_case(b"content-length") {
            return std::str::from_utf8(&line[colon + 1..])
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok());
        }
    }
    None
}

fn decode_chunked_into(raw: &[u8], out: &mut Vec<u8>) {
    let mut dec = StreamChunkDecoder::new();
    dec.push(raw, out);
}

struct StreamChunkDecoder {
    size_acc: usize,
    size_digits: u8,
    ignore_ext: bool,
    rem_in_chunk: usize,
    state: u8,
    done: bool,
}

const DEC_SIZE: u8 = 0;
const DEC_SIZE_LF: u8 = 1;
const DEC_DATA: u8 = 2;
const DEC_DATA_CR: u8 = 3;
const DEC_DATA_LF: u8 = 4;

impl StreamChunkDecoder {
    const fn new() -> Self {
        Self {
            size_acc: 0,
            size_digits: 0,
            ignore_ext: false,
            rem_in_chunk: 0,
            state: DEC_SIZE,
            done: false,
        }
    }

    fn push(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let mut i = 0usize;
        while i < input.len() && !self.done {
            match self.state {
                DEC_DATA => {
                    let take = self.rem_in_chunk.min(input.len() - i);
                    out.extend_from_slice(&input[i..i + take]);
                    i += take;
                    self.rem_in_chunk -= take;
                    if self.rem_in_chunk == 0 {
                        self.state = DEC_DATA_CR;
                    }
                }
                DEC_DATA_CR => {
                    if input[i] == b'\r' {
                        self.state = DEC_DATA_LF;
                    } else if input[i] == b'\n' {
                        self.state = DEC_SIZE;
                    }
                    i += 1;
                }
                DEC_DATA_LF => {
                    if input[i] == b'\n' {
                        self.state = DEC_SIZE;
                    }
                    i += 1;
                }
                DEC_SIZE => {
                    let b = input[i];
                    i += 1;
                    if b == b'\r' {
                        self.state = DEC_SIZE_LF;
                    } else if b == b'\n' {
                        self.finish_size_line();
                    } else if b == b';' {
                        self.ignore_ext = true;
                    } else if !self.ignore_ext {
                        let d = match b {
                            b'0'..=b'9' => (b - b'0') as usize,
                            b'a'..=b'f' => (b - b'a' + 10) as usize,
                            b'A'..=b'F' => (b - b'A' + 10) as usize,
                            b' ' | b'\t' => continue,
                            _ => {
                                self.done = true;
                                return;
                            }
                        };
                        self.size_acc = self.size_acc.saturating_mul(16).saturating_add(d);
                        self.size_digits = self.size_digits.saturating_add(1);
                    }
                }
                _ => {
                    if input[i] == b'\n' {
                        self.finish_size_line();
                    }
                    i += 1;
                }
            }
        }
    }

    #[inline(always)]
    fn finish_size_line(&mut self) {
        if self.size_digits == 0 || self.size_acc == 0 {
            self.done = true;
        } else {
            self.rem_in_chunk = self.size_acc;
            self.state = DEC_DATA;
        }
        self.size_acc = 0;
        self.size_digits = 0;
        self.ignore_ext = false;
    }
}
