use crate::pipeline::PipeOutcome;
use crate::pipeline::http3::engine::Http3Responder;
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
use velda_plugin::RoutePluginPlan;

const MIN_STREAMING_CHUNK_SIZE: usize = 32 * 1024;

const MAX_STREAMING_CHUNK_SIZE: usize = 128 * 1024;

pub(in crate::pipeline::http3) async fn serve_h1(
    req: &mut L7Request,
    responder: Http3Responder,
    upstream: &Arc<Http1Upstream>,
    plan: &Arc<RoutePluginPlan>,
) -> PipeOutcome {
    if !req.headers.contains_key(http::header::HOST)
        && let Some(hv) = velda_http3::server::header::extract_host(&req.headers, &req.uri)
            .and_then(|host| HeaderValue::from_str(host).ok())
    {
        req.headers.insert(http::header::HOST, hv);
    }
    let headers = &req.headers;

    let mut lease = match upstream.acquire().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection for H3->H1 duplex bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(lease.endpoint);

    lease.write_buf.clear();
    let mut send_res = {
        let (stream, write_buf) = lease.split_write();
        velda_http1::client::request::send_request_parts(
            &req.method,
            &req.uri,
            headers,
            &req.body,
            stream,
            write_buf,
        )
        .await
    };

    if send_res.is_err() {
        lease.mark_closed();
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/1.1 upstream connection failed; self-healing with fresh connection"
        );
        if let Ok(mut fresh_lease) = upstream.acquire_fresh().await {
            upstream_addr = Some(fresh_lease.endpoint);
            fresh_lease.write_buf.clear();
            let (stream, write_buf) = fresh_lease.split_write();
            send_res = velda_http1::client::request::send_request_parts(
                &req.method,
                &req.uri,
                headers,
                &req.body,
                stream,
                write_buf,
            )
            .await;
            if send_res.is_err() {
                fresh_lease.mark_closed();
            } else {
                lease = fresh_lease;
            }
        }
    }

    if let Err(e) = send_res {
        lease.mark_closed();
        tracing::warn!(
            error = %e,
            upstream = %upstream.id(),
            "Failed to send request head to HTTP/1.1 upstream for duplex bridge"
        );
        let err_resp = L7Response::from_bytes(
            StatusCode::BAD_GATEWAY,
            format!("502 Bad Gateway: {e}\n").into_bytes(),
        )
        .with_header(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        let _ = responder.send_response(err_resp).await;
        return PipeOutcome::http(
            StatusCode::BAD_GATEWAY.as_u16(),
            req.body.len() as u64,
            0,
            upstream_addr,
            velda_core::Reason::UpstreamError,
        );
    }

    lease.read_buf.clear();
    let (resp_head, framing) = {
        let (stream, read_buf) = lease.split_read();
        match velda_http1::client::response::read_response_head(stream, read_buf, &upstream.config)
            .await
        {
            Ok(parts) => parts,
            Err(e) => {
                lease.mark_closed();
                tracing::warn!(
                    error = %e,
                    upstream = %upstream.id(),
                    "Failed to read HTTP/1.1 response head from upstream for duplex bridge"
                );
                let err_resp = L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                );
                let _ = responder.send_response(err_resp).await;
                return PipeOutcome::http(
                    StatusCode::BAD_GATEWAY.as_u16(),
                    req.body.len() as u64,
                    0,
                    upstream_addr,
                    velda_core::Reason::UpstreamError,
                );
            }
        }
    };

    let conn_close = is_connection_close(&resp_head.headers);

    let mut clean_headers = resp_head.headers;
    velda_http1::client::header::sanitize_headers(&mut clean_headers);

    let mut status = resp_head.status;
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp =
            L7Response::new(status, http::Version::HTTP_3, clean_headers, Body::Empty);
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            &req.state,
            &req.uri,
            &req.headers,
            &mut l7_resp,
        )
        .await;
        status = l7_resp.status;
        clean_headers = l7_resp.headers;
    }

    let is_head = req.method == http::Method::HEAD;
    let is_no_body = status.is_informational()
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body {
        let resp = L7Response::new(status, http::Version::HTTP_3, clean_headers, Body::Empty);
        let _ = responder.send_response(resp).await;
        if conn_close {
            lease.mark_closed();
        }
        return PipeOutcome::http(
            status.as_u16(),
            req.body.len() as u64,
            0,
            upstream_addr,
            velda_core::Reason::Ok,
        );
    }

    let mut stream_sender = match responder.send_stream_response(status, clean_headers).await {
        Ok(s) => s,
        Err(e) => {
            lease.mark_closed();
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to initiate downstream HTTP/3 streaming response for duplex bridge"
            );
            return PipeOutcome::http(
                0,
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::ClientCanceled,
            );
        }
    };

    let mut lease_closed = false;
    let stream_res = {
        let (stream, read_buf) = lease.split_read();
        match framing {
            Http1BodyFraming::Empty => Ok(()),
            Http1BodyFraming::Chunked => loop {
                match velda_http1::client::response::read_next_chunk(stream, read_buf).await {
                    Ok(Some(chunk)) => {
                        if let Err(e) = stream_sender.send_chunk(chunk).await {
                            break Err(e);
                        }
                    }
                    Ok(None) => break Ok(()),
                    Err(_) => {
                        lease_closed = true;
                        break Ok(());
                    }
                }
            },
            Http1BodyFraming::ContentLength(total_len) => {
                let mut remaining = total_len;
                let mut failed = false;
                let chunk_limit = upstream
                    .config
                    .client_body_buffer_size
                    .clamp(MIN_STREAMING_CHUNK_SIZE, MAX_STREAMING_CHUNK_SIZE);
                while remaining > 0 {
                    let to_read = remaining.min(chunk_limit);
                    match velda_http1::client::response::read_chunk_sized(stream, read_buf, to_read)
                        .await
                    {
                        Ok(Some(chunk)) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            if stream_sender.send_chunk(chunk).await.is_err() {
                                failed = true;
                                break;
                            }
                        }
                        Ok(None) => {
                            failed = true;
                            break;
                        }
                        Err(_) => {
                            failed = true;
                            break;
                        }
                    }
                }
                if failed {
                    lease_closed = true;
                }
                Ok(())
            }
        }
    };

    if conn_close || stream_res.is_err() || lease_closed {
        lease.mark_closed();
    }

    lease.read_buf.clear();
    drop(lease);

    let bytes_tx = stream_sender.bytes_sent;
    let _ = stream_sender.finish().await;
    PipeOutcome::http(
        status.as_u16(),
        req.body.len() as u64,
        bytes_tx,
        upstream_addr,
        if stream_res.is_err() {
            velda_core::Reason::ClientCanceled
        } else if lease_closed {
            velda_core::Reason::UpstreamError
        } else {
            velda_core::Reason::Ok
        },
    )
}

pub(in crate::pipeline::http3) async fn serve_h2(
    req: &mut L7Request,
    responder: Http3Responder,
    upstream: &Arc<Http2Upstream>,
    plan: &Arc<RoutePluginPlan>,
) -> PipeOutcome {
    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 connection for H3->H2 duplex bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(lease.endpoint);
    let mut lease = Some(lease);

    let has_body = !req.body.is_empty();

    let (response_fut, mut send_stream) = match client
        .send_request_reusable(req.method, &mut req.uri, &mut req.headers, !has_body)
        .await
    {
        Ok(res) => res,
        Err(e) if e.is_refused_or_goaway() => {
            if let Some(l) = lease.take() {
                l.mark_goaway();
            }
            tracing::debug!(
                upstream = %upstream.id(),
                "HTTP/2 stream refused; self-healing with fresh connection"
            );
            match upstream.acquire_fresh(&upstream.config).await {
                Ok((fresh_client, fresh_lease)) => {
                    upstream_addr = Some(fresh_lease.endpoint);
                    lease = Some(fresh_lease);
                    match fresh_client
                        .send_request_reusable(
                            req.method,
                            &mut req.uri,
                            &mut req.headers,
                            !has_body,
                        )
                        .await
                    {
                        Ok(res) => res,
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                upstream = %upstream.id(),
                                "Failed to dispatch HTTP/2 request on fresh connection"
                            );
                            let err_resp = L7Response::from_bytes(
                                StatusCode::BAD_GATEWAY,
                                format!("502 Bad Gateway: {e}\n").into_bytes(),
                            )
                            .with_header(
                                CONTENT_TYPE,
                                HeaderValue::from_static("text/plain; charset=utf-8"),
                            );
                            let _ = responder.send_response(err_resp).await;
                            return PipeOutcome::http(
                                StatusCode::BAD_GATEWAY.as_u16(),
                                req.body.len() as u64,
                                0,
                                upstream_addr,
                                velda_core::Reason::UpstreamError,
                            );
                        }
                    }
                }
                Err(e) => {
                    let err_resp = L7Response::from_bytes(
                        StatusCode::BAD_GATEWAY,
                        format!("502 Bad Gateway: {e}\n").into_bytes(),
                    );
                    let _ = responder.send_response(err_resp).await;
                    return PipeOutcome::http(
                        StatusCode::BAD_GATEWAY.as_u16(),
                        req.body.len() as u64,
                        0,
                        upstream_addr,
                        velda_core::Reason::UpstreamError,
                    );
                }
            }
        }
        Err(e) => {
            if let Some(l) = lease.as_mut() {
                l.mark_goaway();
            }
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to dispatch HTTP/2 request to upstream for duplex bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::UpstreamError,
            );
        }
    };

    if has_body {
        let _ = send_stream.send_data(req.body.to_bytes(), true);
    }

    let mut response = match response_fut.await {
        Ok(r) => r,
        Err(e) => {
            if let Some(l) = lease.as_mut() {
                l.mark_goaway();
            }
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to await HTTP/2 response headers from upstream for duplex bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::UpstreamError,
            );
        }
    };

    let mut resp_ws = response.headers;
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = L7Response::new(response.status, Version::HTTP_3, resp_ws, Body::Empty);
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            &req.state,
            &req.uri,
            &req.headers,
            &mut l7_resp,
        )
        .await;
        response.status = l7_resp.status;
        resp_ws = l7_resp.headers;
    }

    let is_head = req.method == http::Method::HEAD;
    let is_no_body = response.status.is_informational()
        || response.status == StatusCode::NO_CONTENT
        || response.status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body {
        let resp = L7Response::new(response.status, Version::HTTP_3, resp_ws, Body::Empty);
        let _ = responder.send_response(resp).await;
        return PipeOutcome::http(
            response.status.as_u16(),
            req.body.len() as u64,
            0,
            upstream_addr,
            velda_core::Reason::Ok,
        );
    }

    let mut stream_sender = match responder
        .send_stream_response(response.status, resp_ws)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to initiate downstream HTTP/3 streaming response for duplex bridge"
            );
            return PipeOutcome::http(
                0,
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::ClientCanceled,
            );
        }
    };

    let mut failed = false;
    while let Some(chunk_res) = response.body.recv_chunk().await.transpose() {
        let data = match chunk_res {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e, "HTTP/2 upstream body stream error in duplex bridge");
                failed = true;
                break;
            }
        };

        if stream_sender.send_chunk(data).await.is_err() {
            tracing::debug!("Downstream client disconnected during H3 duplex streaming");
            failed = true;
            break;
        }
    }

    let bytes_tx = stream_sender.bytes_sent;
    let _ = stream_sender.finish().await;
    PipeOutcome::http(
        response.status.as_u16(),
        req.body.len() as u64,
        bytes_tx,
        upstream_addr,
        if failed {
            velda_core::Reason::UpstreamError
        } else {
            velda_core::Reason::Ok
        },
    )
}

pub(in crate::pipeline::http3) async fn serve_h3(
    req: &L7Request,
    responder: Http3Responder,
    upstream: &Arc<Http3Upstream>,
    plan: &Arc<RoutePluginPlan>,
) -> PipeOutcome {
    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 connection for duplex bridge"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(client.target());

    let mut stream_res = client.send_stream_request(req).await;
    let mut _fresh_lease_guard = None;
    if stream_res
        .as_ref()
        .err()
        .is_some_and(|e| e.is_connection_closed())
    {
        lease.mark_goaway();
        drop(lease);
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection for duplex bridge"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_client.target());
            stream_res = fresh_client.send_stream_request(req).await;
            if stream_res.is_err() {
                fresh_lease.mark_goaway();
            }
            _fresh_lease_guard = Some(fresh_lease);
        }
    }

    let mut stream_resp = match stream_res {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream duplex streaming request failed"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            let _ = responder.send_response(err_resp).await;
            return PipeOutcome::http(
                StatusCode::BAD_GATEWAY.as_u16(),
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::UpstreamError,
            );
        }
    };

    let is_head = req.method == http::Method::HEAD;
    let is_no_body = stream_resp.status.is_informational()
        || stream_resp.status == StatusCode::NO_CONTENT
        || stream_resp.status == StatusCode::NOT_MODIFIED;

    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = L7Response::new(
            stream_resp.status,
            stream_resp.version,
            stream_resp.headers,
            Body::Empty,
        );
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            &req.state,
            &req.uri,
            &req.headers,
            &mut l7_resp,
        )
        .await;
        stream_resp.status = l7_resp.status;
        stream_resp.headers = l7_resp.headers;
    }

    if is_head || is_no_body {
        let resp = L7Response::new(
            stream_resp.status,
            stream_resp.version,
            stream_resp.headers,
            Body::Empty,
        );
        let _ = responder.send_response(resp).await;
        return PipeOutcome::http(
            stream_resp.status.as_u16(),
            req.body.len() as u64,
            0,
            upstream_addr,
            velda_core::Reason::Ok,
        );
    }

    let mut stream_sender = match responder
        .send_stream_response(
            stream_resp.status,
            std::mem::replace(
                &mut stream_resp.headers,
                velda_core::HeaderWorkspace::detached(),
            ),
        )
        .await
    {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to initiate downstream HTTP/3 streaming response for duplex bridge"
            );
            return PipeOutcome::http(
                0,
                req.body.len() as u64,
                0,
                upstream_addr,
                velda_core::Reason::ClientCanceled,
            );
        }
    };

    let mut failed = false;
    while let Some(chunk_res) = stream_resp.next_chunk().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(error = %e, "HTTP/3 upstream chunk read error in duplex bridge");
                failed = true;
                break;
            }
        };

        if stream_sender.send_chunk(chunk).await.is_err() {
            tracing::debug!("Downstream client disconnected during H3 duplex streaming");
            failed = true;
            break;
        }
    }

    let bytes_tx = stream_sender.bytes_sent;
    let _ = stream_sender.finish().await;
    PipeOutcome::http(
        stream_resp.status.as_u16(),
        req.body.len() as u64,
        bytes_tx,
        upstream_addr,
        if failed {
            velda_core::Reason::UpstreamError
        } else {
            velda_core::Reason::Ok
        },
    )
}
