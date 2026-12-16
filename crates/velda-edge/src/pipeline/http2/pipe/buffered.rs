use crate::pipeline::DownstreamMeta;
use crate::pipeline::PipeOutcome;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use bytes::Buf;
use bytes::BytesMut;
use http::StatusCode;
use http::Version;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use velda_core::Body;
use velda_core::L7Request;
use velda_core::L7Response;
use velda_http1::server::response::is_connection_close;
use velda_http2::client::connection::Http2Client;
use velda_http2::config::Http2Config;
use velda_http2::outcome::Http2Outcome;
use velda_http2::server::request::Http2ServerRequestHead;
use velda_http2::server::request::Http2StreamReceiver;
use velda_http2::server::response::Http2Responder;
use velda_http3::headers::sanitize_headers;

pub(crate) async fn serve_h1(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    upstream: &Arc<Http1Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    let body = match receiver
        .consume_all_into_slab(Some((&meta.memory_arena, meta.io_owner)))
        .await
    {
        Ok(b) => b,
        Err(e) => {
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_REQUEST,
                format!("400 Bad Request: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::BadRequest,
            );
        }
    };
    let bytes_rx = receiver.bytes_received as u64;

    if (!velda_http2::headers::h2_has_bit(
        req_head.headers.proto_mask(),
        velda_http2::headers::H2_BIT_HOST,
    ) || !req_head
        .headers
        .contains_prehashed(&velda_http2::headers::H2_KEY_HOST))
        && let Some(host) =
            velda_http2::server::request::extract_host(&req_head.headers, &req_head.uri)
        && let Ok(hv) = HeaderValue::from_str(host)
    {
        req_head
            .headers
            .insert_prehashed(&velda_http2::headers::H2_KEY_HOST, hv);
    }

    let mut lease = match upstream.acquire().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection for buffered bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                bytes_rx,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(lease.endpoint);

    let h1_req_headers = &req_head.headers;
    let (stream, write_buf) = lease.split_write();
    let send_res = velda_http1::client::request::send_request_parts(
        &req_head.method,
        &req_head.uri,
        h1_req_headers,
        &body,
        stream,
        write_buf,
    )
    .await;

    if let Err(e) = send_res {
        lease.mark_closed();
        tracing::warn!(
            error = %e,
            upstream = %upstream.id(),
            "Failed to send buffered HTTP/1.1 request to upstream"
        );
        let err_resp = L7Response::from_bytes(
            StatusCode::BAD_GATEWAY,
            format!("502 Bad Gateway: {e}\n").into_bytes(),
        )
        .with_header(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        let _ = responder.send_response(&err_resp);
        return PipeOutcome::http(
            responder.last_status,
            bytes_rx,
            responder.last_bytes_tx,
            upstream_addr,
            velda_core::Reason::UpstreamError,
        );
    }

    let (stream, read_buf) = lease.split_read();
    let (resp_head, framing) =
        match velda_http1::client::response::read_response_head(stream, read_buf, &upstream.config)
            .await
        {
            Ok(res) => res,
            Err(e) => {
                lease.mark_closed();
                tracing::warn!(
                    error = %e,
                    upstream = %upstream.id(),
                    "Failed to read HTTP/1.1 response head from upstream"
                );
                let err_resp = L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                );
                let _ = responder.send_response(&err_resp);
                return PipeOutcome::http(
                    responder.last_status,
                    bytes_rx,
                    responder.last_bytes_tx,
                    upstream_addr,
                    velda_core::Reason::UpstreamError,
                );
            }
        };

    let conn_close = is_connection_close(&resp_head.headers);
    let is_no_body = req_head.method == http::Method::HEAD
        || resp_head.status.is_informational()
        || resp_head.status == StatusCode::NO_CONTENT
        || resp_head.status == StatusCode::NOT_MODIFIED;

    let body = if is_no_body {
        velda_core::Body::Empty
    } else {
        match framing {
            velda_http1::server::request::Http1BodyFraming::Empty => velda_core::Body::Empty,
            velda_http1::server::request::Http1BodyFraming::ContentLength(body_len) => {
                if body_len > upstream.config.max_body_size {
                    lease.mark_closed();
                    let err_resp = L7Response::from_static(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        b"413 Payload Too Large\n",
                    );
                    let _ = responder.send_response(&err_resp);
                    return PipeOutcome::http(
                        responder.last_status,
                        bytes_rx,
                        responder.last_bytes_tx,
                        upstream_addr,
                        velda_core::Reason::UpstreamError,
                    );
                }
                if body_len > 0 {
                    if lease.read_buf.len() < body_len {
                        let needed = body_len - lease.read_buf.len();
                        if lease.read_buf.capacity() - lease.read_buf.len() < needed {
                            lease.read_buf.reserve(needed);
                        }
                    }
                    let mut read_failed = false;
                    {
                        let (stream, read_buf) = lease.split_read();
                        while read_buf.len() < body_len {
                            match stream.read_buf(read_buf).await {
                                Ok(0) => break,
                                Ok(_) => {}
                                Err(_) => {
                                    read_failed = true;
                                    break;
                                }
                            }
                        }
                    }
                    if read_failed {
                        lease.mark_closed();
                    }
                    let actual_len = lease.read_buf.len().min(body_len);
                    let body_bytes = if actual_len <= 4096 && lease.read_buf.capacity() >= 16384 {
                        let b = bytes::Bytes::copy_from_slice(&lease.read_buf[..actual_len]);
                        lease.read_buf.advance(actual_len);
                        b
                    } else {
                        lease.read_buf.split_to(actual_len).freeze()
                    };
                    velda_core::Body::Bytes(body_bytes)
                } else {
                    velda_core::Body::Empty
                }
            }
            velda_http1::server::request::Http1BodyFraming::Chunked => {
                let mut chunked_body = bytes::BytesMut::new();
                let mut failed = false;
                {
                    let (stream, read_buf) = lease.split_read();
                    loop {
                        match velda_http1::client::response::read_next_chunk(stream, read_buf).await
                        {
                            Ok(Some(chunk)) => {
                                if chunked_body.len() + chunk.len() > upstream.config.max_body_size
                                {
                                    failed = true;
                                    break;
                                }
                                chunked_body.extend_from_slice(&chunk);
                            }
                            Ok(None) => break,
                            Err(_) => {
                                failed = true;
                                break;
                            }
                        }
                    }
                }
                if failed {
                    lease.mark_closed();
                    let err_resp = L7Response::from_static(
                        StatusCode::BAD_GATEWAY,
                        b"502 Bad Gateway: upstream chunked read failed\n",
                    );
                    let _ = responder.send_response(&err_resp);
                    return PipeOutcome::http(
                        responder.last_status,
                        bytes_rx,
                        responder.last_bytes_tx,
                        upstream_addr,
                        velda_core::Reason::UpstreamError,
                    );
                }
                velda_core::Body::Bytes(chunked_body.freeze())
            }
        }
    };

    if conn_close {
        lease.mark_closed();
    }

    lease.read_buf.clear();
    drop(lease);

    let mut l7_resp = L7Response::new(
        resp_head.status,
        http::Version::HTTP_2,
        resp_head.headers,
        body,
    );
    if let Some(post_hooks) = &plan.post_response_hooks {
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req_head.uri,
            h1_req_headers,
            &mut l7_resp,
        )
        .await;
    }
    meta.inject_response_headers(&mut l7_resp.headers);
    let _ = responder.send_response_owned(l7_resp);
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        responder.last_bytes_tx,
        upstream_addr,
        velda_core::Reason::Ok,
    )
}

#[allow(clippy::too_many_arguments)]
async fn forward_buffered(
    req_head: &mut Http2ServerRequestHead,
    body: &Body,
    responder: &mut Http2Responder,
    client: &Http2Client,
    meta: &DownstreamMeta,
    config: &Http2Config,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> Result<(), Http2Outcome> {
    let is_head = req_head.method == velda_core::HttpMethod::Head;
    let body_opt = (!body.is_empty()).then(|| body.to_bytes());
    let mut response = client
        .send_buffered_reusable(
            req_head.method,
            &mut req_head.uri,
            &mut req_head.headers,
            body_opt,
        )
        .await?;

    if velda_http2::headers::h2_has_bit(
        response.headers.proto_mask(),
        velda_http2::headers::H2_BIT_CONTENT_TYPE,
    ) && let Some(content_type) = response
        .headers
        .get_prehashed(&velda_http2::headers::H2_KEY_CONTENT_TYPE)
        && let Ok(ct_str) = content_type.to_str()
        && ct_str
            .as_bytes()
            .windows(b"text/event-stream".len())
            .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
    {
        return Err(Http2Outcome::StreamingViolation(
            "Upstream returned text/event-stream (SSE), but server streaming is disabled on this listener".into(),
        ));
    }

    let is_no_body_status = response.status.is_informational()
        || response.status == StatusCode::NO_CONTENT
        || response.status == StatusCode::NOT_MODIFIED;

    let resp_body = if is_head || is_no_body_status {
        Body::Empty
    } else if let Some(inline) = response.body.take_inline_eof() {
        if inline.len() > config.max_body_size {
            return Err(Http2Outcome::PayloadTooLarge(inline.len()));
        }
        Body::Bytes(inline)
    } else if response.body.is_end_stream() {
        Body::Empty
    } else if let Some(first_chunk) = response.body.recv_chunk().await? {
        let len = first_chunk.len();
        if len > config.max_body_size {
            return Err(Http2Outcome::PayloadTooLarge(len));
        }

        if response.body.is_end_stream() {
            Body::Bytes(first_chunk)
        } else {
            let content_length = response
                .headers
                .get(http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<usize>().ok());
            if let Some(cl) = content_length
                && cl > config.max_body_size
            {
                return Err(Http2Outcome::PayloadTooLarge(cl));
            }

            let initial_cap = content_length
                .unwrap_or_else(|| (len.saturating_mul(2)).clamp(16_384, config.max_body_size))
                .min(config.max_body_size);
            let mut body_buf = BytesMut::with_capacity(initial_cap);
            body_buf.extend_from_slice(&first_chunk);

            while let Some(chunk_data) = response.body.recv_chunk().await? {
                if body_buf.len() + chunk_data.len() > config.max_body_size {
                    return Err(Http2Outcome::PayloadTooLarge(
                        body_buf.len() + chunk_data.len(),
                    ));
                }
                body_buf.extend_from_slice(&chunk_data);
            }
            Body::Bytes(body_buf.freeze())
        }
    } else {
        Body::Empty
    };

    let mut resp = L7Response::new(
        response.status,
        Version::HTTP_2,
        response.headers,
        resp_body,
    );
    if let Some(post_hooks) = &plan.post_response_hooks {
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req_head.uri,
            &req_head.headers,
            &mut resp,
        )
        .await;
    }
    meta.inject_response_headers(&mut resp.headers);
    responder.send_response_owned(resp)?;

    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve_h2(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    config: Http2Config,
    upstream: &Arc<Http2Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    let body = match receiver
        .consume_all_into_slab(Some((&meta.memory_arena, meta.io_owner)))
        .await
    {
        Ok(b) => b,
        Err(e) => {
            let mut err_resp = L7Response::from_bytes(
                StatusCode::BAD_REQUEST,
                format!("400 Bad Request: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::BadRequest,
            );
        }
    };
    let bytes_rx = receiver.bytes_received as u64;

    let (client, lease) = match upstream.acquire(&config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 connection"
            );
            let mut err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                bytes_rx,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(lease.endpoint);

    let mut res = forward_buffered(
        &mut req_head,
        &body,
        &mut responder,
        &client,
        &meta,
        &config,
        req_state,
        plan,
    )
    .await;
    if let Err(ref e) = res
        && e.is_refused_or_goaway()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            error = %e,
            "HTTP/2 buffered stream refused or connection closed; self-healing with fresh connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&config).await {
            upstream_addr = Some(fresh_lease.endpoint);
            res = forward_buffered(
                &mut req_head,
                &body,
                &mut responder,
                &fresh_client,
                &meta,
                &config,
                req_state,
                plan,
            )
            .await;
        }
    }

    let completion = match res {
        Ok(()) => velda_core::Reason::Ok,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/2 upstream pipe failed"
            );
            let mut err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            let _ = responder.send_response(&err_resp);
            velda_core::Reason::UpstreamError
        }
    };
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        responder.last_bytes_tx,
        upstream_addr,
        completion,
    )
}

pub(crate) async fn serve_h3(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    upstream: &Arc<Http3Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    let body = match receiver
        .consume_all_into_slab(Some((&meta.memory_arena, meta.io_owner)))
        .await
    {
        Ok(b) => b,
        Err(e) => {
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_REQUEST,
                format!("400 Bad Request: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::BadRequest,
            );
        }
    };
    let bytes_rx = receiver.bytes_received as u64;

    sanitize_headers(&mut req_head.headers);

    let l7_req = L7Request::new(
        req_head.method,
        req_head.uri,
        http::Version::HTTP_3,
        req_head.headers,
        body,
    );

    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 client"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                bytes_rx,
                responder.last_bytes_tx,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(client.target());

    let mut pipe_res = client.send_request(&l7_req).await;
    let mut _fresh_lease_guard = None;
    if pipe_res
        .as_ref()
        .err()
        .is_some_and(|e| e.is_connection_closed())
    {
        lease.mark_goaway();
        drop(lease);
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_client.target());
            pipe_res = fresh_client.send_request(&l7_req).await;
            _fresh_lease_guard = Some(fresh_lease);
        }
    } else {
        drop(lease);
    }

    let completion = match pipe_res {
        Ok(mut resp) => {
            if let Some(post_hooks) = &plan.post_response_hooks {
                velda_plugin::run_post_response_plan(
                    &plan.arena,
                    post_hooks,
                    req_state,
                    &l7_req.uri,
                    &l7_req.headers,
                    &mut resp,
                )
                .await;
            }
            meta.inject_response_headers(&mut resp.headers);
            let _ = responder.send_response(&resp);
            velda_core::Reason::Ok
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream buffered pipe failed"
            );
            let mut err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            let _ = responder.send_response(&err_resp);
            velda_core::Reason::UpstreamError
        }
    };
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        responder.last_bytes_tx,
        upstream_addr,
        completion,
    )
}
