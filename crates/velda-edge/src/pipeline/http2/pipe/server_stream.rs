use crate::pipeline::DownstreamMeta;
use crate::pipeline::PipeOutcome;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use http::StatusCode;
use http::Version;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::sync::Arc;
use velda_core::Body;
use velda_core::L7Request;
use velda_core::L7Response;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::response::is_connection_close;
use velda_http2::client::connection::Http2Client;
use velda_http2::config::Http2Config;
use velda_http2::outcome::Http2Outcome;
use velda_http2::server::request::Http2ServerRequestHead;
use velda_http2::server::request::Http2StreamReceiver;
use velda_http2::server::response::Http2Responder;
use velda_http3::headers::sanitize_headers;
use velda_http3::outcome::Http3Outcome;

pub(crate) async fn serve_h1(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    upstream: &Arc<Http1Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    let body = match receiver.consume_all().await {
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
                "Failed to acquire upstream HTTP/1.1 connection for server-streaming bridge"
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
            "Failed to send request head to HTTP/1.1 upstream"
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
    let (mut resp_head, framing) =
        match velda_http1::client::response::read_response_head(stream, read_buf, &upstream.config)
            .await
        {
            Ok(parts) => parts,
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

    let mut clean_headers = resp_head.headers;
    velda_http1::client::header::sanitize_headers(&mut clean_headers);
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = L7Response::new(
            resp_head.status,
            http::Version::HTTP_2,
            clean_headers,
            velda_core::Body::Empty,
        );
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req_head.uri,
            h1_req_headers,
            &mut l7_resp,
        )
        .await;
        resp_head.status = l7_resp.status;
        clean_headers = l7_resp.headers;
    }
    meta.inject_response_headers(&mut clean_headers);

    let mut stream_sender = match responder.send_stream_response(resp_head.status, &clean_headers) {
        Ok(s) => s,
        Err(e) => {
            lease.mark_closed();
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to initiate downstream HTTP/2 streaming response"
            );
            return PipeOutcome::http(
                responder.last_status,
                bytes_rx,
                responder.last_bytes_tx,
                upstream_addr,
                velda_core::Reason::ClientCanceled,
            );
        }
    };

    let stream_res = match framing {
        Http1BodyFraming::Empty => Ok(()),
        Http1BodyFraming::Chunked => {
            let (stream, read_buf) = lease.split_read();
            loop {
                match velda_http1::client::response::read_next_chunk(stream, read_buf).await {
                    Ok(Some(chunk)) => {
                        if let Err(e) = stream_sender.send_chunk(chunk).await {
                            break Err(e);
                        }
                    }
                    Ok(None) => break Ok(()),
                    Err(_) => {
                        lease.mark_closed();
                        break Ok(());
                    }
                }
            }
        }
        Http1BodyFraming::ContentLength(total_len) => {
            let mut remaining = total_len;
            let mut failed = false;
            let chunk_limit = upstream.config.client_body_buffer_size;
            let (stream, read_buf) = lease.split_read();
            while remaining > 0 {
                let to_read = remaining.min(chunk_limit);
                match velda_http1::client::response::read_chunk_sized(stream, read_buf, to_read)
                    .await
                {
                    Ok(Some(chunk)) => {
                        remaining = remaining.saturating_sub(chunk.len());
                        if let Err(e) = stream_sender.send_chunk(chunk).await {
                            tracing::warn!(error = %e, "Client disconnected during H2 streaming");
                            failed = true;
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => {
                        lease.mark_closed();
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                lease.mark_closed();
            }
            Ok(())
        }
    };

    if conn_close || stream_res.is_err() {
        lease.mark_closed();
    }

    lease.read_buf.clear();
    drop(lease);

    let _ = stream_sender.finish();
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        stream_sender.bytes_sent,
        upstream_addr,
        velda_core::Reason::Ok,
    )
}

#[allow(clippy::too_many_arguments)]
async fn forward_server_stream(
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
    let has_body = !body.is_empty();
    let (response_fut, mut send_stream) = client
        .send_request_reusable(
            req_head.method,
            &mut req_head.uri,
            &mut req_head.headers,
            !has_body,
        )
        .await?;
    if has_body {
        send_stream.send_data(body.to_bytes(), true)?;
    }

    let mut response = response_fut.await?;
    let mut resp_ws = response.headers;
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = L7Response::new(response.status, Version::HTTP_2, resp_ws, Body::Empty);
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req_head.uri,
            &req_head.headers,
            &mut l7_resp,
        )
        .await;
        response.status = l7_resp.status;
        resp_ws = l7_resp.headers;
    }
    meta.inject_response_headers(&mut resp_ws);

    let is_no_body_status = response.status.is_informational()
        || response.status == StatusCode::NO_CONTENT
        || response.status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body_status {
        let resp = L7Response::new(response.status, Version::HTTP_2, resp_ws, Body::Empty);
        responder.send_response(&resp)?;
        return Ok(());
    }

    let mut sender = responder.send_stream_response(response.status, &resp_ws)?;

    let mut total_bytes = 0;
    let coalesce_limit = (config.initial_stream_window_size as usize / 8).clamp(16_384, 65_536);
    let zero_copy_threshold = (coalesce_limit / 4).clamp(8_192, 16_384);
    let mut pending_buf = bytes::BytesMut::with_capacity(coalesce_limit);

    while let Some(data) = response.body.recv_chunk().await? {
        let len = data.len();
        total_bytes += len;

        if total_bytes > config.max_body_size {
            return Err(Http2Outcome::PayloadTooLarge(total_bytes));
        }

        if pending_buf.is_empty() && len >= zero_copy_threshold {
            if sender.send_chunk(data).await.is_err() {
                tracing::debug!("Downstream client disconnected during H2 response streaming");
                responder.last_bytes_tx = sender.bytes_sent;
                return Ok(());
            }
        } else {
            pending_buf.extend_from_slice(&data);
            if pending_buf.len() >= coalesce_limit {
                let to_send = pending_buf.split().freeze();
                if sender.send_chunk(to_send).await.is_err() {
                    tracing::debug!("Downstream client disconnected during H2 response streaming");
                    responder.last_bytes_tx = sender.bytes_sent;
                    return Ok(());
                }
            }
        }
    }

    if !pending_buf.is_empty() {
        let to_send = pending_buf.freeze();
        if sender.send_chunk(to_send).await.is_err() {
            tracing::debug!("Downstream client disconnected during H2 response streaming tail");
            responder.last_bytes_tx = sender.bytes_sent;
            return Ok(());
        }
    }

    responder.last_bytes_tx = sender.bytes_sent;
    let _ = sender.finish();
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
    let body = match receiver.consume_all().await {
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

    let mut res = forward_server_stream(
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
            "HTTP/2 server-stream refused or connection closed; self-healing with fresh connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&config).await {
            upstream_addr = Some(fresh_lease.endpoint);
            res = forward_server_stream(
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
    let body = match receiver.consume_all().await {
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

    let (client, _lease) = match upstream.acquire(&upstream.config).await {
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

    let mut stream_res = client.send_stream_request(&l7_req).await;
    if let Err(Http3Outcome::ConnectionClosed) = stream_res {
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, _fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_client.target());
            stream_res = fresh_client.send_stream_request(&l7_req).await;
        }
    }

    let mut h3_resp = match stream_res {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream server-stream pipe failed"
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
    };

    let mut resp_ws = std::mem::take(&mut h3_resp.headers);
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = L7Response::new(
            h3_resp.status,
            http::Version::HTTP_2,
            resp_ws,
            velda_core::Body::Empty,
        );
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &l7_req.uri,
            &l7_req.headers,
            &mut l7_resp,
        )
        .await;
        h3_resp.status = l7_resp.status;
        resp_ws = l7_resp.headers;
    }
    meta.inject_response_headers(&mut resp_ws);

    let is_no_body = h3_resp.status.is_informational()
        || h3_resp.status == StatusCode::NO_CONTENT
        || h3_resp.status == StatusCode::NOT_MODIFIED;

    if is_no_body {
        let resp = L7Response::new(
            h3_resp.status,
            http::Version::HTTP_2,
            resp_ws,
            velda_core::Body::Empty,
        );
        let _ = responder.send_response(&resp);
        return PipeOutcome::http(
            responder.last_status,
            bytes_rx,
            responder.last_bytes_tx,
            upstream_addr,
            velda_core::Reason::Ok,
        );
    }

    let mut stream_sender = match responder.send_stream_response(h3_resp.status, &resp_ws) {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!(error = %e, "Failed to initiate downstream HTTP/2 streaming response");
            return PipeOutcome::http(
                responder.last_status,
                bytes_rx,
                responder.last_bytes_tx,
                upstream_addr,
                velda_core::Reason::ClientCanceled,
            );
        }
    };

    while let Some(chunk_res) = h3_resp.next_chunk().await {
        match chunk_res {
            Ok(chunk) => {
                if let Err(e) = stream_sender.send_chunk(chunk).await {
                    tracing::debug!(error = %e, "Downstream HTTP/2 client disconnected");
                    return PipeOutcome::http(
                        responder.last_status,
                        bytes_rx,
                        stream_sender.bytes_sent,
                        upstream_addr,
                        velda_core::Reason::ClientCanceled,
                    );
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "Error reading upstream HTTP/3 chunk");
                responder.send_reset(velda_http2::proto::frame::H2ErrorCode::INTERNAL_ERROR);
                return PipeOutcome::http(
                    responder.last_status,
                    bytes_rx,
                    stream_sender.bytes_sent,
                    upstream_addr,
                    velda_core::Reason::UpstreamError,
                );
            }
        }
    }

    let _ = stream_sender.finish();
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        stream_sender.bytes_sent,
        upstream_addr,
        velda_core::Reason::Ok,
    )
}
