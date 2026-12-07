use crate::pipeline::DownstreamMeta;
use crate::pipeline::PipeOutcome;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use bytes::Bytes;
use http::StatusCode;
use http::Version;
use http::header::CONTENT_LENGTH;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use http::header::TRANSFER_ENCODING;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use velda_core::Body;
use velda_core::L7Response;
use velda_http1::server::request::Http1BodyFraming;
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

    req_head
        .headers
        .insert(TRANSFER_ENCODING, HeaderValue::from_static("chunked"));
    req_head.headers.remove(CONTENT_LENGTH);

    let mut lease = match upstream.acquire().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection for duplex bridge"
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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(lease.endpoint);

    let (upstream_stream, read_buf, write_buf) = lease.split_all();
    write_buf.clear();
    if write_buf.capacity() < 1024 {
        write_buf.reserve(1024 - write_buf.capacity());
    }

    let h1_req_headers = &req_head.headers;
    velda_http1::client::request::encode_request_head(
        &req_head.method,
        &req_head.uri,
        h1_req_headers,
        None,
        write_buf,
    );

    if let Err(e) = upstream_stream.write_all(write_buf).await {
        lease.mark_closed();
        tracing::warn!(error = %e, upstream = %upstream.id(), "Failed to send duplex request head");
        let err_resp = L7Response::from_bytes(
            StatusCode::BAD_GATEWAY,
            format!("502 Bad Gateway: {e}\n").into_bytes(),
        );
        let _ = responder.send_response(&err_resp);
        return PipeOutcome::http(
            responder.last_status,
            receiver.bytes_received as u64,
            responder.last_bytes_tx,
            upstream_addr,
            velda_core::InternalStatus::UpstreamError,
        );
    }

    let (mut read_half, mut write_half) = tokio::io::split(upstream_stream);

    let coalesce_limit = upstream.config.client_body_buffer_size;
    let upload_fut = async {
        loop {
            match receiver.recv_coalesced_chunk(coalesce_limit).await {
                Ok(Some(chunk)) => {
                    if !chunk.is_empty()
                        && velda_http1::client::request::send_chunk_vectored(
                            &mut write_half,
                            &chunk,
                        )
                        .await
                        .is_err()
                    {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionReset,
                            "failed to write chunk to upstream",
                        ));
                    }
                    if receiver.is_end_stream() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        e.to_string(),
                    ));
                }
            }
        }
        write_half.write_all(b"0\r\n\r\n").await?;
        write_half.flush().await?;
        Ok::<(), std::io::Error>(())
    };

    let download_fut = async {
        read_buf.clear();
        let (mut resp_head, framing) = velda_http1::client::response::read_response_head(
            &mut read_half,
            read_buf,
            &upstream.config,
        )
        .await
        .map_err(|e| std::io::Error::other(e.to_string()))?;

        let mut clean_headers = resp_head.headers;
        velda_http1::client::header::sanitize_headers(&mut clean_headers);
        if let Some(post_hooks) = &plan.post_response_hooks {
            let mut l7_resp = L7Response::new(
                resp_head.status,
                http::Version::HTTP_2,
                clean_headers,
                velda_core::Body::Empty,
            );
            velda_plugin::run_post_response_plugins(
                post_hooks,
                req_state,
                h1_req_headers,
                &mut l7_resp,
            );
            resp_head.status = l7_resp.status;
            clean_headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut clean_headers);

        let mut stream_sender = responder
            .send_stream_response(resp_head.status, &clean_headers)
            .map_err(|e| std::io::Error::other(e.to_string()))?;

        match framing {
            Http1BodyFraming::Empty => {}
            Http1BodyFraming::Chunked => loop {
                match velda_http1::client::response::read_next_chunk(&mut read_half, read_buf).await
                {
                    Ok(Some(chunk)) => {
                        stream_sender
                            .send_chunk(chunk)
                            .await
                            .map_err(|e| std::io::Error::other(e.to_string()))?;
                    }
                    Ok(None) => break,
                    Err(e) => {
                        responder.last_bytes_tx = stream_sender.bytes_sent;
                        return Err(std::io::Error::other(e.to_string()));
                    }
                }
            },
            Http1BodyFraming::ContentLength(total_len) => {
                let mut remaining = total_len;
                let chunk_limit = upstream.config.client_body_buffer_size;
                while remaining > 0 {
                    let to_read = remaining.min(chunk_limit);
                    match velda_http1::client::response::read_chunk_sized(
                        &mut read_half,
                        read_buf,
                        to_read,
                    )
                    .await
                    {
                        Ok(Some(chunk)) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            stream_sender
                                .send_chunk(chunk)
                                .await
                                .map_err(|e| std::io::Error::other(e.to_string()))?;
                        }
                        Ok(None) => break,
                        Err(e) => {
                            responder.last_bytes_tx = stream_sender.bytes_sent;
                            return Err(std::io::Error::other(e.to_string()));
                        }
                    }
                }
            }
        }

        responder.last_bytes_tx = stream_sender.bytes_sent;
        let _ = stream_sender.finish();
        Ok::<(), std::io::Error>(())
    };

    let failed = {
        let mut upload_pinned = std::pin::pin!(upload_fut);
        let mut download_pinned = std::pin::pin!(download_fut);

        tokio::select! {
            res = &mut download_pinned => res.is_err(),
            res = &mut upload_pinned => {
                if res.is_err() {
                    true
                } else {
                    download_pinned.await.is_err()
                }
            }
        }
    };

    if failed {
        lease.mark_closed();
        tracing::warn!(upstream = %upstream.id(), "Duplex H2 to H1 bridge encountered error");
    }
    PipeOutcome::http(
        responder.last_status,
        receiver.bytes_received as u64,
        responder.last_bytes_tx,
        upstream_addr,
        if failed {
            velda_core::InternalStatus::UpstreamError
        } else {
            velda_core::InternalStatus::Completed
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve_h2(
    req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    config: Http2Config,
    upstream: &Arc<Http2Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    let (client, lease) = match upstream.acquire(&config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 connection"
            );
            let mut responder = responder;
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            if !receiver.is_end_stream() {
                let _ = responder.send_response_and_cancel_upload(&err_resp);
            } else {
                let _ = responder.send_response(&err_resp);
            }
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(lease.endpoint);

    let duplex_res = async {
        let is_head = req_head.method == http::Method::HEAD;
        let is_empty_upload = receiver.is_end_stream();
        let (response_fut, mut send_stream) = client
            .send_request(
                req_head.method.clone(),
                req_head.uri.clone(),
                req_head.headers.clone(),
                is_empty_upload,
            )
            .await?;

        let upload_coalesce = 65_536;

        let upload_task = async move {
            if is_empty_upload {
                return Ok::<u64, Http2Outcome>(0);
            }
            let mut sent_end_stream = false;
            while !receiver.is_end_stream() {
                let Some(chunk) = receiver.recv_coalesced_chunk(upload_coalesce).await? else {
                    break;
                };
                if chunk.is_empty() {
                    if receiver.is_end_stream() {
                        break;
                    }
                    continue;
                }
                let is_last = receiver.is_end_stream();
                if send_stream.send_chunk(chunk, is_last).await.is_err() {
                    return Ok(receiver.bytes_received as u64);
                }
                if is_last {
                    sent_end_stream = true;
                    break;
                }
            }
            if !sent_end_stream {
                let _ = send_stream.send_data(Bytes::new(), true);
            }
            Ok::<u64, Http2Outcome>(receiver.bytes_received as u64)
        };

        let config_max_body = config.max_body_size;
        let mut responder = responder;
        let download_task = async move {
            let mut response = response_fut.await?;
            let mut resp_ws = response.headers;
            if let Some(post_hooks) = &plan.post_response_hooks {
                let mut l7_resp =
                    L7Response::new(response.status, Version::HTTP_2, resp_ws, Body::Empty);
                velda_plugin::run_post_response_plugins(
                    post_hooks,
                    req_state,
                    &req_head.headers,
                    &mut l7_resp,
                );
                response.status = l7_resp.status;
                resp_ws = l7_resp.headers;
            }
            meta.inject_response_headers(&mut resp_ws);

            let is_no_body_status = response.status.is_informational()
                || response.status == StatusCode::NO_CONTENT
                || response.status == StatusCode::NOT_MODIFIED;

            if is_head || is_no_body_status {
                let resp = L7Response::new(response.status, Version::HTTP_2, resp_ws, Body::Empty);
                responder.send_response_and_cancel_upload(&resp)?;
                return Ok::<(u16, u64), Http2Outcome>((responder.last_status, 0));
            }

            let mut sender = responder.send_stream_response(response.status, &resp_ws)?;
            let mut total_bytes = 0;

            while let Some(data) = response.body.recv_chunk().await? {
                total_bytes += data.len();
                if total_bytes > config_max_body {
                    return Err(Http2Outcome::PayloadTooLarge(total_bytes));
                }
                if !data.is_empty() && sender.send_chunk(data).await.is_err() {
                    tracing::debug!("Downstream client disconnected during H2 duplex streaming");
                    return Ok((responder.last_status, sender.bytes_sent));
                }
            }

            let tx = sender.bytes_sent;
            let _ = sender.finish();
            Ok((responder.last_status, tx))
        };

        let (up_res, down_res) = tokio::join!(upload_task, download_task);
        let rx = up_res?;
        let (status, tx) = down_res?;
        Ok::<(u16, u64, u64), Http2Outcome>((status, rx, tx))
    }
    .await;

    match duplex_res {
        Ok((status, rx, tx)) => PipeOutcome::http(
            status,
            rx,
            tx,
            upstream_addr,
            velda_core::InternalStatus::Completed,
        ),
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/2 upstream duplex pipe failed"
            );
            PipeOutcome::http(
                0,
                0,
                0,
                upstream_addr,
                velda_core::InternalStatus::UpstreamError,
            )
        }
    }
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
    sanitize_headers(&mut req_head.headers);

    let (client, _lease) = match upstream.acquire(&upstream.config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 client for duplex stream"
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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(client.target());

    let (first_chunk, mut is_fin) = match receiver.recv_coalesced_chunk(65_536).await {
        Ok(Some(c)) => {
            let fin = receiver.is_end_stream();
            (Some(c), fin)
        }
        Ok(None) => (None, true),
        Err(e) => {
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_REQUEST,
                format!("400 Bad Request: {e}\n").into_bytes(),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                upstream_addr,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };

    let h3_req_headers = if plan.post_response_hooks.is_some() {
        req_head.headers.clone()
    } else {
        std::mem::take(&mut req_head.headers)
    };
    let (sender, response_rx) = match client
        .open_stream(
            req_head.method,
            req_head.uri,
            h3_req_headers,
            first_chunk,
            is_fin,
        )
        .await
    {
        Ok(parts) => parts,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to open HTTP/3 duplex stream"
            );
            let err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            let _ = responder.send_response(&err_resp);
            return PipeOutcome::http(
                responder.last_status,
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                upstream_addr,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };

    let failed = {
        let upload_task = async {
            if !is_fin {
                let coalesce_limit = (upstream.config.max_body_size / 32).clamp(65_536, 262_144);
                while let Ok(Some(chunk)) = receiver.recv_coalesced_chunk(coalesce_limit).await {
                    let chunk_fin = receiver.is_end_stream();
                    if !chunk.is_empty() && sender.send_chunk_fin(chunk, chunk_fin).await.is_err() {
                        return Err(());
                    }
                    if chunk_fin {
                        is_fin = true;
                        break;
                    }
                }
                if !is_fin {
                    let _ = sender.finish().await;
                }
            }
            Ok::<(), ()>(())
        };

        let download_task = async {
            let mut resp_stream = match response_rx.await {
                Ok(Ok(r)) => r,
                _ => return Err(()),
            };

            let mut resp_ws = std::mem::take(&mut resp_stream.headers);
            if let Some(post_hooks) = &plan.post_response_hooks {
                let mut l7_resp = L7Response::new(
                    resp_stream.status,
                    http::Version::HTTP_2,
                    resp_ws,
                    velda_core::Body::Empty,
                );
                velda_plugin::run_post_response_plugins(
                    post_hooks,
                    req_state,
                    &req_head.headers,
                    &mut l7_resp,
                );
                resp_stream.status = l7_resp.status;
                resp_ws = l7_resp.headers;
            }
            meta.inject_response_headers(&mut resp_ws);

            let mut stream_sender =
                match responder.send_stream_response(resp_stream.status, &resp_ws) {
                    Ok(s) => s,
                    Err(_) => return Err(()),
                };

            while let Some(chunk_res) = resp_stream.next_chunk().await {
                match chunk_res {
                    Ok(chunk) => {
                        if stream_sender.send_chunk(chunk).await.is_err() {
                            responder.last_bytes_tx = stream_sender.bytes_sent;
                            return Err(());
                        }
                    }
                    Err(_) => {
                        responder.last_bytes_tx = stream_sender.bytes_sent;
                        return Err(());
                    }
                }
            }

            responder.last_bytes_tx = stream_sender.bytes_sent;
            let _ = stream_sender.finish();
            Ok::<(), ()>(())
        };

        let mut upload_pinned = std::pin::pin!(upload_task);
        let mut download_pinned = std::pin::pin!(download_task);

        tokio::select! {
            res = &mut download_pinned => {
                res.is_err()
            }
            res = &mut upload_pinned => {
                let up_err = res.is_err();
                download_pinned.await.is_err() || up_err
            }
        }
    };
    PipeOutcome::http(
        responder.last_status,
        receiver.bytes_received as u64,
        responder.last_bytes_tx,
        upstream_addr,
        if failed {
            velda_core::InternalStatus::UpstreamError
        } else {
            velda_core::InternalStatus::Completed
        },
    )
}
