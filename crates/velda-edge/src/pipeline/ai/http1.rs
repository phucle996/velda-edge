use std::io::IoSlice;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_ai::auth::extract_bearer;
use velda_ai::cache::{CacheHit, CacheHitTier};
use velda_ai::error::OpenAiErrorKind;
use velda_ai::guardrail::{
    AiGuardrailEngine, GUARDRAIL_SSE_TERMINATE_EVENT, GuardrailInputOutcome, SseGuardrailScanner,
};
use velda_ai::metrics::global_ai_metrics;
use velda_ai::router::NO_MODEL_QUOTA;
use velda_ai::scanner::{
    AiEndpointKind, SseUsageScanner, ensure_include_usage, match_openai_path, scan_openai_request,
    scan_usage,
};
use velda_core::clock::{fast_elapsed_ns, fast_now};
use velda_http2::proto::frame::H2ErrorCode;

use super::{
    CacheLookupState, KeyInflightGuard, MAX_EMBEDDING_RESP_BYTES, MAX_HEADER_BYTES,
    ModelInflightGuard, QuotaChargeCtx, SCRATCH_IDLE_CAP, SCRATCH_SHRINK_THRESHOLD, SseCaptureBuf,
    StreamChunkDecoder, UpstreamForwardErr, build_h2_upstream_request, build_models_list_json,
    header_disables_cache, header_has_chunked, header_has_close, lookup_ai_cache,
    parse_content_length, parse_status_code, reason_phrase, shrink_scratch, store_ai_cache_miss,
    write_vectored_all,
};
use crate::app::gateway::drain::{enter_inflight_request, is_worker_draining};
use crate::runtime::SharedRuntime;
use crate::runtime::ai::{AiCacheRuntime, AiGatewayRuntime, AiListenerRuntime};
use crate::upstream::ai::{AiTransportKind, AiUpstream};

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
    cache_bypass: bool,
}

const _: () = {
    assert!(std::mem::size_of::<Span>() == 8);
    assert!(std::mem::size_of::<ParsedHttpHead>() <= 64);
};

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

async fn write_models_list<S: AsyncWrite + Unpin>(
    stream: &mut S,
    hdr_buf: &mut Vec<u8>,
    body_buf: &mut Vec<u8>,
    ai_rt: &AiGatewayRuntime,
    listener: &AiListenerRuntime,
    key_idx: u32,
    keep_alive: bool,
) -> std::io::Result<()> {
    build_models_list_json(ai_rt, listener, key_idx, body_buf);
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

async fn read_http_head<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    idle_timeout: Duration,
) -> Result<Option<ParsedHttpHead>, OpenAiErrorKind> {
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(OpenAiErrorKind::PayloadTooLarge);
        }
        buf.reserve(4096);
        let read_res = tokio::time::timeout(idle_timeout, stream.read_buf(buf)).await;
        let Ok(Ok(n)) = read_res else {
            return Ok(None);
        };
        if n == 0 {
            return Ok(None);
        }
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
    let mut cache_bypass = false;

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
        } else if name.eq_ignore_ascii_case(b"cache-control") && header_disables_cache(val) {
            cache_bypass = true;
        }
    }

    Ok(Some(ParsedHttpHead {
        content_length,
        header_end,
        auth,
        method,
        path,
        chunked,
        keep_alive,
        cache_bypass,
    }))
}

async fn write_cached_sse<S: AsyncWrite + Unpin>(
    stream: &mut S,
    hdr_buf: &mut Vec<u8>,
    hit: &CacheHit,
    keep_alive: bool,
) -> std::io::Result<()> {
    hdr_buf.clear();
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nX-Velda-Cache: ",
    );
    hdr_buf.extend_from_slice(hit.tier.header_value().as_bytes());
    hdr_buf.extend_from_slice(b"\r\nContent-Length: ");
    hdr_buf.extend_from_slice(ibuf.format(hit.payload.len()).as_bytes());
    hdr_buf.extend_from_slice(if keep_alive {
        b"\r\nConnection: keep-alive\r\n\r\n"
    } else {
        b"\r\nConnection: close\r\n\r\n"
    });
    let mut slices = [IoSlice::new(hdr_buf), IoSlice::new(&hit.payload)];
    write_vectored_all(stream, &mut slices).await?;
    stream.flush().await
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
        loop {
            let nl = loop {
                if let Some(pos) = read_buf.windows(2).position(|w| w == b"\r\n") {
                    break pos;
                }
                read_buf.reserve(4096);
                let n = stream
                    .read_buf(read_buf)
                    .await
                    .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                if n == 0 {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                if read_buf.len() > MAX_HEADER_BYTES {
                    return Err(OpenAiErrorKind::PayloadTooLarge);
                }
            };
            let line = std::str::from_utf8(&read_buf[..nl])
                .map_err(|_| OpenAiErrorKind::InvalidJson)?
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let size = usize::from_str_radix(line, 16).map_err(|_| OpenAiErrorKind::InvalidJson)?;
            read_buf.drain(..nl + 2);
            if size == 0 {
                while read_buf.len() < 2 {
                    read_buf.reserve(64);
                    let n = stream
                        .read_buf(read_buf)
                        .await
                        .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                    if n == 0 {
                        break;
                    }
                }
                if read_buf.starts_with(b"\r\n") {
                    read_buf.drain(..2);
                }
                return Ok(());
            }
            if out.len().saturating_add(size) > max_body_bytes {
                return Err(OpenAiErrorKind::PayloadTooLarge);
            }
            while read_buf.len() < size + 2 {
                read_buf.reserve(4096);
                let n = stream
                    .read_buf(read_buf)
                    .await
                    .map_err(|_| OpenAiErrorKind::InvalidJson)?;
                if n == 0 {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
            }
            out.extend_from_slice(&read_buf[..size]);
            read_buf.drain(..size + 2);
        }
    }

    let cl = content_length.unwrap_or(0);
    if cl > max_body_bytes {
        return Err(OpenAiErrorKind::PayloadTooLarge);
    }
    if cl == 0 {
        return Ok(());
    }
    out.reserve(cl);
    let take_from_buf = read_buf.len().min(cl);
    if take_from_buf > 0 {
        out.extend_from_slice(&read_buf[..take_from_buf]);
        read_buf.drain(..take_from_buf);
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

pub(super) async fn serve_ai_http1<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    listener_hash: u32,
    fallback_max_body: usize,
    fallback_idle_timeout: Duration,
    shared_runtime: SharedRuntime,
) {
    let mut read_buf = Vec::with_capacity(8192);
    let mut body_buf = Vec::with_capacity(4096);
    let mut inject_buf = Vec::with_capacity(4096);
    let mut hdr_buf = Vec::with_capacity(1024);
    let mut resp_buf = Vec::with_capacity(8192);
    let mut plain_buf = Vec::with_capacity(8192);

    loop {
        let rt = shared_runtime.load();
        let ai_rt = rt.ai.clone();
        let Some(listener) = ai_rt.listeners.get(&listener_hash).cloned() else {
            return;
        };
        drop(rt);

        let idle_timeout = if listener.idle_timeout.is_zero() {
            fallback_idle_timeout
        } else {
            listener.idle_timeout
        };
        let max_body = if listener.max_body_bytes == 0 {
            fallback_max_body
        } else {
            listener.max_body_bytes
        };

        if is_worker_draining() && read_buf.is_empty() {
            return;
        }
        let req = match read_http_head(&mut stream, &mut read_buf, idle_timeout).await {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(err) => {
                let _ = write_openai_error(&mut stream, &mut hdr_buf, err, false).await;
                return;
            }
        };

        let _inflight = enter_inflight_request();
        let keep_alive = req.keep_alive && !is_worker_draining();
        let now_unix = velda_core::clock::coarse_sec();

        let endpoint_res =
            match_openai_path(req.method.slice(&read_buf), req.path.slice(&read_buf));
        let auth_res = match req.auth.and_then(|s| extract_bearer(s.slice(&read_buf))) {
            Some(tok) => ai_rt.keys.authenticate(tok, now_unix),
            None => Err(OpenAiErrorKind::Unauthorized),
        };
        let path_slice = req.path.slice(&read_buf);
        let path_len = path_slice.len().min(256);
        let mut path_buf = [0u8; 256];
        path_buf[..path_len].copy_from_slice(&path_slice[..path_len]);
        read_buf.drain(..req.header_end);

        let endpoint_kind = match endpoint_res {
            Ok(k) => k,
            Err(err) => {
                let _ = write_openai_error(&mut stream, &mut hdr_buf, err, false).await;
                return;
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

        let mut scan = match scan_openai_request(&body_buf) {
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

        let model_slot = match listener.models.resolve_model(scan.model) {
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

        if !ai_rt.keys.is_model_id_allowed(key_idx, model_slot.model_id) {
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

        let guardrail_ref = listener.guardrail_for(model_slot.guardrail_idx);
        if let Some(guardrail) = guardrail_ref {
            match guardrail.evaluate_json_input(&body_buf, &mut inject_buf) {
                GuardrailInputOutcome::Pass => {}
                GuardrailInputOutcome::Redacted => {
                    global_ai_metrics().inc_guardrail_redacted();
                    std::mem::swap(&mut body_buf, &mut inject_buf);
                    inject_buf.clear();
                    scan = match scan_openai_request(&body_buf) {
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
                }
                GuardrailInputOutcome::Blocked(_) => {
                    global_ai_metrics().inc_guardrail_blocked();
                    if write_openai_error(
                        &mut stream,
                        &mut hdr_buf,
                        OpenAiErrorKind::GuardrailBlocked,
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
            }
        }

        let Some(upstream) = listener.upstreams.get(model_slot.upstream_idx as usize) else {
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

        if model_slot.quota_idx != NO_MODEL_QUOTA
            && let Err(err) = listener
                .model_ledger
                .try_acquire_inflight(model_slot.quota_idx)
        {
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
        let _model_guard = ModelInflightGuard {
            ledger: &listener.model_ledger,
            quota_idx: model_slot.quota_idx,
        };

        let b5 = velda_core::clock::bucket_5h();
        let b7 = velda_core::clock::bucket_7d();
        if let Err(err) = listener.ledger.check_quota(core_lane, key_idx, b5, b7) {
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

        if model_slot.quota_idx != NO_MODEL_QUOTA
            && let Err(err) =
                listener
                    .model_ledger
                    .check_quota(core_lane, model_slot.quota_idx, b5, b7)
        {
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

        let quota_ctx = QuotaChargeCtx {
            key_ledger: &listener.ledger,
            key_idx,
            model_ledger: &listener.model_ledger,
            model_quota_idx: model_slot.quota_idx,
        };

        let mut cache_state: Option<CacheLookupState> = None;
        let mut cache_hdr: Option<&'static str> = None;
        if endpoint_kind.requires_streaming()
            && let Some(ref cache_rt) = listener.cache
        {
            let cache_start = fast_now();
            let (hit, state) = lookup_ai_cache(
                cache_rt,
                key_idx,
                scan.model,
                &body_buf,
                req.cache_bypass,
                now_unix,
            )
            .await;
            if let Some(hit) = hit {
                global_ai_metrics().record_request(200);
                global_ai_metrics().observe_ttft_ms(fast_elapsed_ns(cache_start) / 1_000_000);
                global_ai_metrics()
                    .record_cache_hit(hit.tier == CacheHitTier::L2Semantic, hit.total_tokens);
                if cache_rt.cache.charge_quota_on_hit && hit.total_tokens > 0 {
                    quota_ctx.charge(core_lane, hit.total_tokens, now_unix);
                }
                let wrote_ok = write_cached_sse(&mut stream, &mut hdr_buf, &hit, keep_alive)
                    .await
                    .is_ok();
                shrink_scratch(&mut body_buf);
                shrink_scratch(&mut inject_buf);
                if !wrote_ok || !keep_alive {
                    return;
                }
                continue;
            }
            cache_hdr = Some(if state.is_some() { "MISS" } else { "BYPASS" });
            cache_state = state;
        }

        let forward_body: &[u8] = if endpoint_kind.needs_stream_options_usage()
            && ensure_include_usage(&body_buf, &scan, &mut inject_buf)
        {
            &inject_buf
        } else {
            &body_buf
        };

        let cache_rt_ref = listener.cache.as_ref();
        let upstream_res = if upstream.transport == AiTransportKind::Http2 {
            forward_to_llm_h2(
                &mut stream,
                &mut read_buf,
                upstream,
                scan.prefix_hash,
                &path_buf[..path_len],
                forward_body,
                endpoint_kind,
                keep_alive,
                quota_ctx,
                core_lane,
                now_unix,
                guardrail_ref,
                cache_rt_ref,
                cache_state,
                cache_hdr,
                &mut hdr_buf,
                &mut plain_buf,
            )
            .await
        } else {
            forward_to_llm_h1(
                &mut stream,
                &mut read_buf,
                upstream,
                scan.prefix_hash,
                &path_buf[..path_len],
                forward_body,
                endpoint_kind,
                keep_alive,
                quota_ctx,
                core_lane,
                now_unix,
                guardrail_ref,
                cache_rt_ref,
                cache_state,
                cache_hdr,
                &mut hdr_buf,
                &mut resp_buf,
                &mut plain_buf,
            )
            .await
        };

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
        if is_worker_draining() {
            return;
        }
    }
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
async fn forward_to_llm_h2<S: AsyncRead + AsyncWrite + Unpin>(
    downstream: &mut S,
    downstream_read_buf: &mut Vec<u8>,
    upstream: &AiUpstream,
    prefix_hash: u64,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    keep_alive: bool,
    quota_ctx: QuotaChargeCtx<'_>,
    core_lane: usize,
    now_unix: u64,
    guardrail: Option<&AiGuardrailEngine>,
    cache_rt: Option<&Arc<AiCacheRuntime>>,
    cache_state: Option<CacheLookupState>,
    cache_hdr: Option<&'static str>,
    hdr_buf: &mut Vec<u8>,
    plain_buf: &mut Vec<u8>,
) -> Result<bool, UpstreamForwardErr> {
    let mut lease = upstream
        .acquire_http2(prefix_hash)
        .await
        .map_err(UpstreamForwardErr::BeforeHeaders)?;

    let start = fast_now();
    let (mut response, mut send_stream) = loop {
        let (uri, headers) = build_h2_upstream_request(upstream, req_path, endpoint_kind)
            .map_err(UpstreamForwardErr::BeforeHeaders)?;
        let sent = lease
            .client
            .send_request(velda_core::HttpMethod::Post, uri, headers, body.is_empty())
            .await;
        let (resp_fut, mut send_stream) = match sent {
            Ok(pair) => pair,
            Err(_) if lease.is_reused => {
                lease
                    .reconnect_fresh()
                    .await
                    .map_err(UpstreamForwardErr::BeforeHeaders)?;
                continue;
            }
            Err(_) => {
                lease.mark_endpoint_unhealthy();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamBadGateway,
                ));
            }
        };
        if !body.is_empty()
            && send_stream
                .send_data(Bytes::copy_from_slice(body), true)
                .is_err()
        {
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

        let wait_res = tokio::select! {
            biased;
            res = tokio::time::timeout(upstream.ttft_timeout, resp_fut) => res,
            _ = wait_downstream_eof(downstream, downstream_read_buf) => {
                send_stream.send_reset(H2ErrorCode::CANCEL);
                return Err(UpstreamForwardErr::MidStreamIo);
            }
        };
        match wait_res {
            Ok(Ok(resp)) => break (resp, send_stream),
            Ok(Err(_)) if lease.is_reused => {
                lease
                    .reconnect_fresh()
                    .await
                    .map_err(UpstreamForwardErr::BeforeHeaders)?;
                continue;
            }
            Ok(Err(_)) => {
                lease.mark_endpoint_unhealthy();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamBadGateway,
                ));
            }
            Err(_) => {
                send_stream.send_reset(H2ErrorCode::CANCEL);
                lease.mark_endpoint_unhealthy();
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamTimeout,
                ));
            }
        }
    };

    let ttft_ms = fast_elapsed_ns(start) / 1_000_000;
    let status = response.status.as_u16();
    let mut ibuf = itoa::Buffer::new();

    if endpoint_kind == AiEndpointKind::Embeddings {
        plain_buf.clear();
        while let Some(chunk) = response.body.recv_chunk().await.map_err(|_| {
            lease.mark_goaway();
            UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
        })? {
            if plain_buf.len().saturating_add(chunk.len()) > MAX_EMBEDDING_RESP_BYTES {
                send_stream.send_reset(H2ErrorCode::CANCEL);
                return Err(UpstreamForwardErr::BeforeHeaders(
                    OpenAiErrorKind::UpstreamBadGateway,
                ));
            }
            plain_buf.extend_from_slice(&chunk);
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
            quota_ctx.charge(core_lane, usage.total_tokens, now_unix);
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
        hdr_buf
            .extend_from_slice(b"\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache");
        if let Some(ch) = cache_hdr {
            hdr_buf.extend_from_slice(b"\r\nX-Velda-Cache: ");
            hdr_buf.extend_from_slice(ch.as_bytes());
        }
        hdr_buf.extend_from_slice(b"\r\nTransfer-Encoding: chunked\r\nConnection: ");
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
    let mut capture = (status == 200 && cache_state.is_some()).then(SseCaptureBuf::new);
    let mut guard_scanner = if status == 200 {
        guardrail
            .filter(|g| g.scan_output)
            .map(|_| SseGuardrailScanner::new())
    } else {
        None
    };
    let mut head_sent = false;
    loop {
        let next = tokio::select! {
            biased;
            res = response.body.recv_chunk() => res,
            _ = wait_downstream_eof(downstream, downstream_read_buf) => {
                send_stream.send_reset(H2ErrorCode::CANCEL);
                return Err(UpstreamForwardErr::MidStreamIo);
            }
        };
        match next {
            Ok(Some(chunk)) => {
                if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                    && gs.feed(&chunk, ge).is_some()
                {
                    global_ai_metrics().inc_guardrail_output_blocked();
                    send_stream.send_reset(H2ErrorCode::CANCEL);
                    let pref = if !head_sent {
                        Some(hdr_buf.as_slice())
                    } else {
                        None
                    };
                    let _ =
                        write_http_chunk_ex(downstream, pref, GUARDRAIL_SSE_TERMINATE_EVENT, true)
                            .await;
                    return Ok(keep_alive);
                }
                scanner.feed(&chunk);
                if let Some(cap) = capture.as_mut() {
                    cap.push(&chunk);
                }
                let pref = if !head_sent {
                    head_sent = true;
                    Some(hdr_buf.as_slice())
                } else {
                    None
                };
                if write_http_chunk_ex(downstream, pref, &chunk, false)
                    .await
                    .is_err()
                {
                    send_stream.send_reset(H2ErrorCode::CANCEL);
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            }
            Ok(None) => {
                let pref = if !head_sent {
                    Some(hdr_buf.as_slice())
                } else {
                    None
                };
                write_http_chunk_ex(downstream, pref, b"", true)
                    .await
                    .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
                break;
            }
            Err(_) => {
                send_stream.send_reset(H2ErrorCode::CANCEL);
                return Err(UpstreamForwardErr::MidStreamIo);
            }
        }
    }

    if status == 200 {
        if let Some(usage) = scanner.finish() {
            global_ai_metrics().add_tokens(usage.input_tokens, usage.output_tokens);
            let total_ms = fast_elapsed_ns(start) / 1_000_000;
            if let Some(tpot) = total_ms
                .saturating_sub(ttft_ms)
                .checked_div(usage.output_tokens)
            {
                global_ai_metrics().observe_tpot_ms(tpot);
            }
            quota_ctx.charge(core_lane, usage.total_tokens, now_unix);
            if let (Some(crt), Some(st), Some(payload)) =
                (cache_rt, cache_state, capture.and_then(|c| c.finish()))
            {
                store_ai_cache_miss(crt, core_lane, st, payload, usage.total_tokens, now_unix);
            }
        } else {
            global_ai_metrics().inc_missing_usage();
            tracing::warn!(
                upstream = %upstream.id,
                "Upstream LLM H2 SSE stream completed without OpenAI usage object"
            );
        }
    }

    Ok(keep_alive)
}

#[allow(clippy::too_many_arguments)]
async fn forward_to_llm_h1<S: AsyncRead + AsyncWrite + Unpin>(
    downstream: &mut S,
    downstream_read_buf: &mut Vec<u8>,
    upstream: &AiUpstream,
    prefix_hash: u64,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    keep_alive: bool,
    quota_ctx: QuotaChargeCtx<'_>,
    core_lane: usize,
    now_unix: u64,
    guardrail: Option<&AiGuardrailEngine>,
    cache_rt: Option<&Arc<AiCacheRuntime>>,
    cache_state: Option<CacheLookupState>,
    cache_hdr: Option<&'static str>,
    hdr_buf: &mut Vec<u8>,
    resp_buf: &mut Vec<u8>,
    plain_buf: &mut Vec<u8>,
) -> Result<bool, UpstreamForwardErr> {
    let mut lease = upstream
        .acquire(prefix_hash)
        .await
        .map_err(UpstreamForwardErr::BeforeHeaders)?;

    let start = fast_now();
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
    if let Some(key) = upstream.provider_api_key.as_deref() {
        hdr_buf.extend_from_slice(b"\r\nAuthorization: Bearer ");
        hdr_buf.extend_from_slice(key);
    }
    let mut ibuf = itoa::Buffer::new();
    hdr_buf.extend_from_slice(b"\r\nContent-Length: ");
    hdr_buf.extend_from_slice(ibuf.format(body.len()).as_bytes());
    hdr_buf.extend_from_slice(b"\r\nConnection: keep-alive\r\n\r\n");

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
            resp_buf.reserve(4096);
            let read_res = tokio::select! {
                biased;
                res = tokio::time::timeout(upstream.ttft_timeout, lease.read_buf(resp_buf)) => res,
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

    let ttft_ms = fast_elapsed_ns(start) / 1_000_000;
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
        if is_chunked {
            let mut decoder = StreamChunkDecoder::new();
            decoder.push(&resp_buf[header_end..], plain_buf);
            while !decoder.done {
                resp_buf.clear();
                resp_buf.reserve(8192);
                let n = lease.read_buf(resp_buf).await.map_err(|_| {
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
                decoder.push(resp_buf, plain_buf);
            }
        } else {
            plain_buf.extend_from_slice(&resp_buf[header_end..]);
            let target = content_length.unwrap_or(MAX_EMBEDDING_RESP_BYTES);
            while plain_buf.len() < target {
                let to_read = (target - plain_buf.len()).min(16384);
                plain_buf.reserve(to_read);
                let n = (&mut *lease)
                    .take(to_read as u64)
                    .read_buf(plain_buf)
                    .await
                    .map_err(|_| {
                        lease.mark_closed();
                        UpstreamForwardErr::BeforeHeaders(OpenAiErrorKind::UpstreamBadGateway)
                    })?;
                if n == 0 {
                    lease.mark_closed();
                    break;
                }
                if plain_buf.len() > MAX_EMBEDDING_RESP_BYTES {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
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
            quota_ctx.charge(core_lane, usage.total_tokens, now_unix);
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
        hdr_buf
            .extend_from_slice(b"\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache");
        if let Some(ch) = cache_hdr {
            hdr_buf.extend_from_slice(b"\r\nX-Velda-Cache: ");
            hdr_buf.extend_from_slice(ch.as_bytes());
        }
        hdr_buf.extend_from_slice(b"\r\nTransfer-Encoding: chunked\r\nConnection: ");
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
    let mut capture = (status == 200 && cache_state.is_some()).then(SseCaptureBuf::new);
    let mut guard_scanner = if status == 200 {
        guardrail
            .filter(|g| g.scan_output)
            .map(|_| SseGuardrailScanner::new())
    } else {
        None
    };
    let initial = &resp_buf[header_end..];
    let mut term_sent = false;

    if is_chunked {
        let mut decoder = StreamChunkDecoder::new();
        plain_buf.clear();
        decoder.push(initial, plain_buf);
        if !plain_buf.is_empty() || decoder.done {
            if !plain_buf.is_empty() {
                if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                    && gs.feed(plain_buf, ge).is_some()
                {
                    global_ai_metrics().inc_guardrail_output_blocked();
                    lease.mark_closed();
                    let _ = write_http_chunk_ex(
                        downstream,
                        Some(hdr_buf),
                        GUARDRAIL_SSE_TERMINATE_EVENT,
                        true,
                    )
                    .await;
                    return Ok(keep_alive);
                }
                scanner.feed(plain_buf);
                if let Some(cap) = capture.as_mut() {
                    cap.push(plain_buf);
                }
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
            resp_buf.clear();
            resp_buf.reserve(8192);
            let n = tokio::select! {
                biased;
                res = lease.read_buf(resp_buf) => match res {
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
            decoder.push(resp_buf, plain_buf);
            if !plain_buf.is_empty() || decoder.done {
                if !plain_buf.is_empty() {
                    if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                        && gs.feed(plain_buf, ge).is_some()
                    {
                        global_ai_metrics().inc_guardrail_output_blocked();
                        lease.mark_closed();
                        let _ = write_http_chunk_ex(
                            downstream,
                            None,
                            GUARDRAIL_SSE_TERMINATE_EVENT,
                            true,
                        )
                        .await;
                        return Ok(keep_alive);
                    }
                    scanner.feed(plain_buf);
                    if let Some(cap) = capture.as_mut() {
                        cap.push(plain_buf);
                    }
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
            if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                && gs.feed(&initial[..take], ge).is_some()
            {
                global_ai_metrics().inc_guardrail_output_blocked();
                lease.mark_closed();
                let _ = write_http_chunk_ex(
                    downstream,
                    Some(hdr_buf),
                    GUARDRAIL_SSE_TERMINATE_EVENT,
                    true,
                )
                .await;
                return Ok(keep_alive);
            }
            scanner.feed(&initial[..take]);
            if let Some(cap) = capture.as_mut() {
                cap.push(&initial[..take]);
            }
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
            let to_read = rem.min(16384);
            resp_buf.clear();
            resp_buf.reserve(to_read);
            let read_res = {
                let mut limited = (&mut *lease).take(to_read as u64);
                tokio::select! {
                    biased;
                    res = limited.read_buf(resp_buf) => Some(res),
                    _ = wait_downstream_eof(downstream, downstream_read_buf) => None,
                }
            };
            let n = match read_res {
                Some(Ok(n)) => n,
                Some(Err(_)) | None => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            };
            if n == 0 {
                lease.mark_closed();
                break;
            }
            if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                && gs.feed(resp_buf, ge).is_some()
            {
                global_ai_metrics().inc_guardrail_output_blocked();
                lease.mark_closed();
                let _ = write_http_chunk_ex(downstream, None, GUARDRAIL_SSE_TERMINATE_EVENT, true)
                    .await;
                return Ok(keep_alive);
            }
            scanner.feed(resp_buf);
            if let Some(cap) = capture.as_mut() {
                cap.push(resp_buf);
            }
            rem = rem.saturating_sub(n);
            let done_now = rem == 0;
            if write_http_chunk_ex(downstream, None, resp_buf, done_now)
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
            let total_ms = fast_elapsed_ns(start) / 1_000_000;
            if let Some(tpot) = total_ms
                .saturating_sub(ttft_ms)
                .checked_div(usage.output_tokens)
            {
                global_ai_metrics().observe_tpot_ms(tpot);
            }
            quota_ctx.charge(core_lane, usage.total_tokens, now_unix);
            if let (Some(crt), Some(st), Some(payload)) =
                (cache_rt, cache_state, capture.and_then(|c| c.finish()))
            {
                store_ai_cache_miss(crt, core_lane, st, payload, usage.total_tokens, now_unix);
            }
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
