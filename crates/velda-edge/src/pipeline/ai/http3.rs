use std::io::IoSlice;
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use http::header::{AUTHORIZATION, CACHE_CONTROL};
use http::{StatusCode, Version};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use velda_ai::auth::extract_bearer;
use velda_ai::cache::CacheHitTier;
use velda_ai::error::OpenAiErrorKind;
use velda_ai::guardrail::{
    AiGuardrailEngine, GUARDRAIL_SSE_TERMINATE_EVENT, GuardrailInputOutcome, SseGuardrailScanner,
};
use velda_ai::metrics::global_ai_metrics;
use velda_ai::quota::AiQuotaLedger;
use velda_ai::scanner::{
    AiEndpointKind, SseUsageScanner, ensure_include_usage, match_openai_path, scan_openai_request,
    scan_usage,
};
use velda_core::clock::{fast_elapsed_ns, fast_now};
use velda_core::{Body, L7Request, L7Response};
use velda_http2::proto::frame::H2ErrorCode;
use velda_sock::{Datagram, UdpSocket};

use super::{
    CacheLookupState, KeyInflightGuard, MAX_EMBEDDING_RESP_BYTES, MAX_HEADER_BYTES, SseCaptureBuf,
    StreamChunkDecoder, UpstreamForwardErr, build_h2_upstream_request, build_json_headers,
    build_models_list_json, build_sse_headers, header_disables_cache, header_has_chunked,
    header_has_close, lookup_ai_cache, parse_content_length, parse_status_code,
    store_ai_cache_miss, write_vectored_all,
};
use crate::app::gateway::drain::enter_inflight_request;
use crate::pipeline::http3::{
    Http3Responder, Http3WorkerPool, get_or_init_h3_workers, send_outgoing_packets,
};
use crate::runtime::SharedRuntime;
use crate::runtime::ai::AiCacheRuntime;
use crate::upstream::ai::AiUpstream;

#[cold]
#[inline(never)]
async fn send_h3_openai_error(responder: Http3Responder, err: OpenAiErrorKind) {
    let status = err.status_code();
    global_ai_metrics().record_request(status);
    let sc = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let resp = L7Response::new(
        sc,
        Version::HTTP_3,
        build_json_headers(),
        Body::Bytes(Bytes::from_static(err.body_json())),
    );
    let _ = responder.send_response(resp).await;
}

pub(crate) async fn handle_ai_http3_udp(
    listener_id: Arc<str>,
    socket: Arc<UdpSocket>,
    datagram: Datagram,
    fallback_max_body: usize,
    runtime: &SharedRuntime,
    precomputed_workers: Option<&Http3WorkerPool>,
) {
    let worker = if let Some(pool) = precomputed_workers {
        pool.get_worker_for_socket(&socket)
    } else {
        let Some(pool) = get_or_init_h3_workers(&listener_id, runtime) else {
            return;
        };
        pool.get_worker_for_socket(&socket)
    };

    worker.register_socket(&socket);

    let now = Instant::now();
    let (outgoing, requests) = {
        let mut engine = worker.engine.lock();
        engine.handle_datagram(
            now,
            datagram.peer_ip,
            datagram.peer_port_be,
            Some((datagram.local_ip, datagram.local_port_be)),
            datagram.data(),
        )
    };
    worker.notify.notify_one();

    send_outgoing_packets(&socket, outgoing).await;

    if requests.is_empty() {
        return;
    }

    let listener_hash = velda_core::fnv1a_hash_32(listener_id.as_ref());
    for req_event in requests {
        let worker = worker.clone();
        let runtime = runtime.clone();
        tokio::spawn(async move {
            let responder = Http3Responder::new(
                req_event.handle,
                req_event.stream_id,
                worker.response_tx.clone(),
            );
            if req_event.is_early_data && !req_event.request.method.is_safe() {
                global_ai_metrics().record_request(425);
                let resp = L7Response::new(
                    StatusCode::TOO_EARLY,
                    Version::HTTP_3,
                    build_json_headers(),
                    Body::Bytes(Bytes::from_static(
                        br#"{"error":{"message":"0-RTT early data rejected for non-idempotent AI request","type":"invalid_request_error","param":null,"code":"too_early"}}"#,
                    )),
                );
                let _ = responder.send_response(resp).await;
                return;
            }
            handle_ai_h3_request(
                req_event.request,
                responder,
                listener_hash,
                fallback_max_body,
                runtime,
            )
            .await;
        });
    }
}

async fn handle_ai_h3_request(
    req: L7Request,
    responder: Http3Responder,
    listener_hash: u32,
    fallback_max_body: usize,
    runtime: SharedRuntime,
) {
    let _inflight = enter_inflight_request();
    let rt = runtime.load();
    let ai_rt = rt.ai.clone();
    let Some(listener) = ai_rt.listener(listener_hash).cloned() else {
        return;
    };
    drop(rt);

    let max_body_bytes = if listener.max_body_bytes == 0 {
        fallback_max_body
    } else {
        listener.max_body_bytes
    };
    let now_unix = velda_core::clock::coarse_sec();
    let method_bytes = req.method.as_str().as_bytes();
    let raw_path = req
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or(req.uri.path());

    let (err_responder, err) = 'err: {
        let endpoint_kind = match match_openai_path(method_bytes, raw_path.as_bytes()) {
            Ok(k) => k,
            Err(err) => break 'err (responder, err),
        };

        let auth_tok = req
            .headers
            .get(&AUTHORIZATION)
            .and_then(|v| extract_bearer(v.as_bytes()));
        let key_idx = match auth_tok {
            Some(tok) => match ai_rt.keys.authenticate(tok, now_unix) {
                Ok(idx) => idx,
                Err(err) => break 'err (responder, err),
            },
            None => break 'err (responder, OpenAiErrorKind::Unauthorized),
        };

        if endpoint_kind == AiEndpointKind::ListModels {
            let mut body_buf = Vec::with_capacity(256);
            build_models_list_json(&ai_rt, &listener, key_idx, &mut body_buf);
            global_ai_metrics().record_request(200);
            let resp = L7Response::new(
                StatusCode::OK,
                Version::HTTP_3,
                build_json_headers(),
                Body::Bytes(Bytes::from(body_buf)),
            );
            let _ = responder.send_response(resp).await;
            return;
        }

        let mut body_bytes = req.body.to_bytes();
        if body_bytes.len() > max_body_bytes {
            break 'err (responder, OpenAiErrorKind::PayloadTooLarge);
        }

        if let Some(ref guardrail) = listener.guardrail {
            let mut guard_buf = Vec::new();
            match guardrail.evaluate_json_input(&body_bytes, &mut guard_buf) {
                GuardrailInputOutcome::Pass => {}
                GuardrailInputOutcome::Redacted => {
                    global_ai_metrics().inc_guardrail_redacted();
                    body_bytes = Bytes::from(guard_buf);
                }
                GuardrailInputOutcome::Blocked(_) => {
                    global_ai_metrics().inc_guardrail_blocked();
                    break 'err (responder, OpenAiErrorKind::GuardrailBlocked);
                }
            }
        }

        let scan = match scan_openai_request(&body_bytes) {
            Ok(s) => s,
            Err(err) => break 'err (responder, err),
        };
        if scan.model.is_empty() {
            break 'err (responder, OpenAiErrorKind::MissingModel);
        }
        if endpoint_kind.requires_streaming() && scan.stream != Some(true) {
            break 'err (responder, OpenAiErrorKind::StreamingRequired);
        }
        if !ai_rt.keys.is_model_allowed(key_idx, scan.model) {
            break 'err (responder, OpenAiErrorKind::ModelNotAllowed);
        }

        let upstream_idx = match listener.models.resolve_model(scan.model) {
            Ok(u) => u,
            Err(err) => break 'err (responder, err),
        };
        let Some(upstream) = listener.upstreams.get(upstream_idx as usize) else {
            break 'err (responder, OpenAiErrorKind::ModelUnavailable);
        };

        let core_lane = velda_core::worker::current_core_lane();
        if let Err(err) = listener.ledger.try_acquire_inflight(key_idx) {
            global_ai_metrics().inc_quota_rejected();
            break 'err (responder, err);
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
            break 'err (responder, err);
        }

        let cache_bypass = req
            .headers
            .get(&CACHE_CONTROL)
            .is_some_and(|v| header_disables_cache(v.as_bytes()));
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
                &body_bytes,
                cache_bypass,
                now_unix,
            )
            .await;
            if let Some(hit) = hit {
                global_ai_metrics().record_request(200);
                global_ai_metrics().observe_ttft_ms(fast_elapsed_ns(cache_start) / 1_000_000);
                global_ai_metrics()
                    .record_cache_hit(hit.tier == CacheHitTier::L2Semantic, hit.total_tokens);
                if cache_rt.cache.charge_quota_on_hit && hit.total_tokens > 0 {
                    listener
                        .ledger
                        .charge_tokens(core_lane, key_idx, hit.total_tokens, now_unix);
                }
                let resp = L7Response::new(
                    StatusCode::OK,
                    Version::HTTP_3,
                    build_sse_headers(200, Some(hit.tier.header_value())),
                    Body::Bytes(Bytes::copy_from_slice(&hit.payload)),
                );
                let _ = responder.send_response(resp).await;
                return;
            }
            cache_hdr = Some(if state.is_some() { "MISS" } else { "BYPASS" });
            cache_state = state;
        }

        let mut inject_buf = Vec::new();
        let forward_body: &[u8] = if endpoint_kind.needs_stream_options_usage()
            && ensure_include_usage(&body_bytes, &scan, &mut inject_buf)
        {
            &inject_buf
        } else {
            &body_bytes
        };

        let err_responder = responder.clone();
        let guardrail_ref = listener.guardrail.as_deref();
        let cache_rt_ref = listener.cache.as_ref();
        let res = if upstream.is_http2() {
            forward_h3_to_h2(
                responder,
                upstream,
                scan.prefix_hash,
                raw_path.as_bytes(),
                forward_body,
                endpoint_kind,
                &listener.ledger,
                core_lane,
                key_idx,
                now_unix,
                guardrail_ref,
                cache_rt_ref,
                cache_state,
                cache_hdr,
            )
            .await
        } else {
            forward_h3_to_h1(
                responder,
                upstream,
                scan.prefix_hash,
                raw_path.as_bytes(),
                forward_body,
                endpoint_kind,
                &listener.ledger,
                core_lane,
                key_idx,
                now_unix,
                guardrail_ref,
                cache_rt_ref,
                cache_state,
                cache_hdr,
            )
            .await
        };

        if let Err(UpstreamForwardErr::BeforeHeaders(err)) = res {
            if matches!(err, OpenAiErrorKind::ModelUnavailable) {
                global_ai_metrics().inc_model_unavailable();
            }
            break 'err (err_responder, err);
        }
        return;
    };
    send_h3_openai_error(err_responder, err).await;
}

#[allow(clippy::too_many_arguments)]
async fn forward_h3_to_h2(
    responder: Http3Responder,
    upstream: &AiUpstream,
    prefix_hash: u64,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    ledger: &AiQuotaLedger,
    core_lane: usize,
    key_idx: u32,
    now_unix: u64,
    guardrail: Option<&AiGuardrailEngine>,
    cache_rt: Option<&Arc<AiCacheRuntime>>,
    cache_state: Option<CacheLookupState>,
    cache_hdr: Option<&'static str>,
) -> Result<(), UpstreamForwardErr> {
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

        match tokio::time::timeout(upstream.ttft_timeout, resp_fut).await {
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
    let sc = response.status;

    if endpoint_kind == AiEndpointKind::Embeddings {
        let mut plain_buf = Vec::with_capacity(4096);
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
            let Some(usage) = scan_usage(&plain_buf) else {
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
        let resp = L7Response::new(
            sc,
            Version::HTTP_3,
            build_json_headers(),
            Body::Bytes(Bytes::from(plain_buf)),
        );
        responder
            .send_response(resp)
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
        return Ok(());
    }

    global_ai_metrics().record_request(status);
    if status == 200 {
        global_ai_metrics().observe_ttft_ms(ttft_ms);
    }

    let mut sender = responder
        .send_stream_response(
            sc,
            build_sse_headers(status, if status == 200 { cache_hdr } else { None }),
        )
        .await
        .map_err(|_| {
            send_stream.send_reset(H2ErrorCode::CANCEL);
            UpstreamForwardErr::MidStreamIo
        })?;

    let mut scanner = SseUsageScanner::new();
    let mut capture = (status == 200 && cache_state.is_some()).then(SseCaptureBuf::new);
    let mut guard_scanner = if status == 200 {
        guardrail
            .filter(|g| g.scans_output())
            .map(|_| SseGuardrailScanner::new())
    } else {
        None
    };
    while let Some(chunk) = response.body.recv_chunk().await.map_err(|_| {
        send_stream.send_reset(H2ErrorCode::CANCEL);
        UpstreamForwardErr::MidStreamIo
    })? {
        if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
            && gs.feed(&chunk, ge).is_some()
        {
            global_ai_metrics().inc_guardrail_output_blocked();
            send_stream.send_reset(H2ErrorCode::CANCEL);
            let _ = sender
                .send_chunk(Bytes::from_static(GUARDRAIL_SSE_TERMINATE_EVENT))
                .await;
            let _ = sender.finish().await;
            return Ok(());
        }
        scanner.feed(&chunk);
        if let Some(cap) = capture.as_mut() {
            cap.push(&chunk);
        }
        if sender.send_chunk(chunk).await.is_err() {
            send_stream.send_reset(H2ErrorCode::CANCEL);
            return Err(UpstreamForwardErr::MidStreamIo);
        }
    }
    sender
        .finish()
        .await
        .map_err(|_| UpstreamForwardErr::MidStreamIo)?;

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
            ledger.charge_tokens(core_lane, key_idx, usage.total_tokens, now_unix);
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

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn forward_h3_to_h1(
    responder: Http3Responder,
    upstream: &AiUpstream,
    prefix_hash: u64,
    req_path: &[u8],
    body: &[u8],
    endpoint_kind: AiEndpointKind,
    ledger: &AiQuotaLedger,
    core_lane: usize,
    key_idx: u32,
    now_unix: u64,
    guardrail: Option<&AiGuardrailEngine>,
    cache_rt: Option<&Arc<AiCacheRuntime>>,
    cache_state: Option<CacheLookupState>,
    cache_hdr: Option<&'static str>,
) -> Result<(), UpstreamForwardErr> {
    let mut lease = upstream
        .acquire(prefix_hash)
        .await
        .map_err(UpstreamForwardErr::BeforeHeaders)?;

    let start = fast_now();
    let mut hdr_buf = Vec::with_capacity(512);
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

    let mut resp_buf = Vec::with_capacity(8192);
    let header_end = loop {
        resp_buf.clear();
        let write_ok = {
            let mut slices = [IoSlice::new(&hdr_buf), IoSlice::new(body)];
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
            match tokio::time::timeout(upstream.ttft_timeout, lease.read_buf(&mut resp_buf)).await {
                Ok(Ok(0)) => {
                    if lease.is_reused && resp_buf.is_empty() {
                        stale_eof = true;
                        break None;
                    }
                    lease.mark_endpoint_unhealthy();
                    return Err(UpstreamForwardErr::BeforeHeaders(
                        OpenAiErrorKind::UpstreamBadGateway,
                    ));
                }
                Ok(Ok(_)) => {}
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
    let sc = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let is_chunked = header_has_chunked(head);
    let upstream_close = header_has_close(head);
    let content_length = parse_content_length(head);
    if upstream_close || (!is_chunked && content_length.is_none()) {
        lease.mark_closed();
    }

    if endpoint_kind == AiEndpointKind::Embeddings {
        let mut plain_buf = Vec::with_capacity(4096);
        if is_chunked {
            let mut decoder = StreamChunkDecoder::new();
            decoder.push(&resp_buf[header_end..], &mut plain_buf);
            while !decoder.done {
                resp_buf.clear();
                resp_buf.reserve(8192);
                let n = lease.read_buf(&mut resp_buf).await.map_err(|_| {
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
                decoder.push(&resp_buf, &mut plain_buf);
            }
        } else {
            plain_buf.extend_from_slice(&resp_buf[header_end..]);
            let target = content_length.unwrap_or(MAX_EMBEDDING_RESP_BYTES);
            while plain_buf.len() < target {
                let to_read = (target - plain_buf.len()).min(16384);
                plain_buf.reserve(to_read);
                let n = (&mut *lease)
                    .take(to_read as u64)
                    .read_buf(&mut plain_buf)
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
            let Some(usage) = scan_usage(&plain_buf) else {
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
        let resp = L7Response::new(
            sc,
            Version::HTTP_3,
            build_json_headers(),
            Body::Bytes(Bytes::from(plain_buf)),
        );
        responder
            .send_response(resp)
            .await
            .map_err(|_| UpstreamForwardErr::MidStreamIo)?;
        return Ok(());
    }

    global_ai_metrics().record_request(status);
    if status == 200 {
        global_ai_metrics().observe_ttft_ms(ttft_ms);
    }

    let mut sender = responder
        .send_stream_response(
            sc,
            build_sse_headers(status, if status == 200 { cache_hdr } else { None }),
        )
        .await
        .map_err(|_| {
            lease.mark_closed();
            UpstreamForwardErr::MidStreamIo
        })?;

    let mut scanner = SseUsageScanner::new();
    let mut capture = (status == 200 && cache_state.is_some()).then(SseCaptureBuf::new);
    let mut guard_scanner = if status == 200 {
        guardrail
            .filter(|g| g.scans_output())
            .map(|_| SseGuardrailScanner::new())
    } else {
        None
    };
    let initial = &resp_buf[header_end..];
    let mut plain_buf = Vec::with_capacity(4096);

    if is_chunked {
        let mut decoder = StreamChunkDecoder::new();
        decoder.push(initial, &mut plain_buf);
        if !plain_buf.is_empty() {
            if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                && gs.feed(&plain_buf, ge).is_some()
            {
                global_ai_metrics().inc_guardrail_output_blocked();
                lease.mark_closed();
                let _ = sender
                    .send_chunk(Bytes::from_static(GUARDRAIL_SSE_TERMINATE_EVENT))
                    .await;
                let _ = sender.finish().await;
                return Ok(());
            }
            scanner.feed(&plain_buf);
            if let Some(cap) = capture.as_mut() {
                cap.push(&plain_buf);
            }
            if sender
                .send_chunk(Bytes::copy_from_slice(&plain_buf))
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
            plain_buf.clear();
        }
        while !decoder.done {
            resp_buf.clear();
            resp_buf.reserve(8192);
            match lease.read_buf(&mut resp_buf).await {
                Ok(0) => {
                    lease.mark_closed();
                    break;
                }
                Ok(_) => {}
                Err(_) => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            }
            decoder.push(&resp_buf, &mut plain_buf);
            if !plain_buf.is_empty() {
                if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                    && gs.feed(&plain_buf, ge).is_some()
                {
                    global_ai_metrics().inc_guardrail_output_blocked();
                    lease.mark_closed();
                    let _ = sender
                        .send_chunk(Bytes::from_static(GUARDRAIL_SSE_TERMINATE_EVENT))
                        .await;
                    let _ = sender.finish().await;
                    return Ok(());
                }
                scanner.feed(&plain_buf);
                if let Some(cap) = capture.as_mut() {
                    cap.push(&plain_buf);
                }
                if sender
                    .send_chunk(Bytes::copy_from_slice(&plain_buf))
                    .await
                    .is_err()
                {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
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
                let _ = sender
                    .send_chunk(Bytes::from_static(GUARDRAIL_SSE_TERMINATE_EVENT))
                    .await;
                let _ = sender.finish().await;
                return Ok(());
            }
            scanner.feed(&initial[..take]);
            if let Some(cap) = capture.as_mut() {
                cap.push(&initial[..take]);
            }
            rem = rem.saturating_sub(take);
            if sender
                .send_chunk(Bytes::copy_from_slice(&initial[..take]))
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
        }
        while rem > 0 {
            let to_read = rem.min(16384);
            resp_buf.clear();
            resp_buf.reserve(to_read);
            let n = match (&mut *lease)
                .take(to_read as u64)
                .read_buf(&mut resp_buf)
                .await
            {
                Ok(0) => {
                    lease.mark_closed();
                    break;
                }
                Ok(n) => n,
                Err(_) => {
                    lease.mark_closed();
                    return Err(UpstreamForwardErr::MidStreamIo);
                }
            };
            if let (Some(gs), Some(ge)) = (guard_scanner.as_mut(), guardrail)
                && gs.feed(&resp_buf, ge).is_some()
            {
                global_ai_metrics().inc_guardrail_output_blocked();
                lease.mark_closed();
                let _ = sender
                    .send_chunk(Bytes::from_static(GUARDRAIL_SSE_TERMINATE_EVENT))
                    .await;
                let _ = sender.finish().await;
                return Ok(());
            }
            scanner.feed(&resp_buf);
            if let Some(cap) = capture.as_mut() {
                cap.push(&resp_buf);
            }
            rem = rem.saturating_sub(n);
            if sender
                .send_chunk(Bytes::copy_from_slice(&resp_buf))
                .await
                .is_err()
            {
                lease.mark_closed();
                return Err(UpstreamForwardErr::MidStreamIo);
            }
        }
    }

    sender
        .finish()
        .await
        .map_err(|_| UpstreamForwardErr::MidStreamIo)?;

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
            ledger.charge_tokens(core_lane, key_idx, usage.total_tokens, now_unix);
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

    Ok(())
}
