use crate::pipeline::DownstreamMeta;
use crate::pipeline::PipeOutcome;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use bytes::Bytes;
use bytes::BytesMut;
use http::StatusCode;
use http::Version;
use http::header::CONTENT_LENGTH;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use http::header::TRANSFER_ENCODING;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use velda_core::Body;
use velda_core::L7Response;
use velda_http1::server::response::is_connection_close;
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

    let coalesce_limit = upstream.config.client_body_buffer_size;
    let (first_chunk, is_fin) = match receiver.recv_coalesced_chunk(coalesce_limit).await {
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
                None,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };

    let is_chunked = if velda_http2::headers::h2_has_bit(
        req_head.headers.proto_mask(),
        velda_http2::headers::H2_BIT_CONTENT_LENGTH,
    ) && req_head
        .headers
        .contains_prehashed(&velda_http2::headers::H2_KEY_CONTENT_LENGTH)
    {
        if velda_http2::headers::h2_has_bit(
            req_head.headers.proto_mask(),
            velda_http2::headers::H2_BIT_TRANSFER_ENCODING,
        ) {
            req_head
                .headers
                .remove_prehashed(&velda_http2::headers::H2_KEY_TRANSFER_ENCODING);
        }
        false
    } else if is_fin {
        let len = first_chunk.as_ref().map_or(0, |c| c.len());
        req_head.headers.insert_prehashed(
            &velda_http2::headers::H2_KEY_CONTENT_LENGTH,
            HeaderValue::from(len),
        );
        if velda_http2::headers::h2_has_bit(
            req_head.headers.proto_mask(),
            velda_http2::headers::H2_BIT_TRANSFER_ENCODING,
        ) {
            req_head
                .headers
                .remove_prehashed(&velda_http2::headers::H2_KEY_TRANSFER_ENCODING);
        }
        false
    } else {
        req_head
            .headers
            .insert(TRANSFER_ENCODING, HeaderValue::from_static("chunked"));
        req_head.headers.remove(CONTENT_LENGTH);
        true
    };

    let mut lease = match upstream.acquire().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection for client-streaming bridge"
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
    let initial_cap = 1024
        + if !is_chunked {
            first_chunk.as_ref().map_or(0, |c| c.len())
        } else {
            0
        };
    if write_buf.capacity() < initial_cap {
        write_buf.reserve(initial_cap - write_buf.capacity());
    }
    let h1_req_headers = &req_head.headers;
    velda_http1::client::request::encode_request_head(
        &req_head.method,
        &req_head.uri,
        h1_req_headers,
        None,
        write_buf,
    );

    let (resp_res, should_close) = {
        let (mut read_half, mut write_half) = tokio::io::split(upstream_stream);

        let upload_fut = async {
            if !is_chunked {
                if let Some(chunk) = first_chunk {
                    write_buf.extend_from_slice(&chunk);
                }
                write_half.write_all(write_buf).await?;
                if !is_fin {
                    while let Some(chunk) = receiver
                        .recv_coalesced_chunk(coalesce_limit)
                        .await
                        .map_err(|e| std::io::Error::other(e.to_string()))?
                    {
                        if !chunk.is_empty() {
                            write_half.write_all(&chunk).await?;
                        }
                        if receiver.is_end_stream() {
                            break;
                        }
                    }
                }
            } else {
                write_half.write_all(write_buf).await?;
                if let Some(chunk) = first_chunk
                    && !chunk.is_empty()
                {
                    velda_http1::client::request::send_chunk_vectored(&mut write_half, &chunk)
                        .await
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                }
                if is_fin {
                    write_half.write_all(b"0\r\n\r\n").await?;
                } else {
                    while let Some(chunk) = receiver
                        .recv_coalesced_chunk(coalesce_limit)
                        .await
                        .map_err(|e| std::io::Error::other(e.to_string()))?
                    {
                        if !chunk.is_empty() {
                            velda_http1::client::request::send_chunk_vectored(
                                &mut write_half,
                                &chunk,
                            )
                            .await
                            .map_err(|e| std::io::Error::other(e.to_string()))?;
                        }
                        if receiver.is_end_stream() {
                            break;
                        }
                    }
                    write_half.write_all(b"0\r\n\r\n").await?;
                }
            }
            write_half.flush().await?;
            Ok::<(), std::io::Error>(())
        };

        let download_fut = async {
            read_buf.clear();
            loop {
                match read_half.read_buf(read_buf).await {
                    Ok(0) => {
                        if let Ok(Some(resp)) = velda_http1::client::response::decode_response(
                            read_buf,
                            &upstream.config,
                        ) {
                            return Ok(resp);
                        } else {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::UnexpectedEof,
                                "upstream closed connection prematurely",
                            ));
                        }
                    }
                    Ok(_) => {
                        if let Ok(Some(resp)) = velda_http1::client::response::decode_response(
                            read_buf,
                            &upstream.config,
                        ) {
                            return Ok(resp);
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
        };

        let mut upload_pinned = std::pin::pin!(upload_fut);
        let mut download_pinned = std::pin::pin!(download_fut);

        let mut upload_done = false;
        let res = tokio::select! {
            resp = &mut download_pinned => resp,
            upload_res = &mut upload_pinned => {
                upload_done = upload_res.is_ok();
                if let Err(e) = upload_res {
                    tracing::warn!(error = %e, "Upload to HTTP/1.1 backend failed");
                }
                download_pinned.await
            }
        };

        match res {
            Ok(resp) => {
                let close = !upload_done || is_connection_close(&resp.headers);
                (Ok(resp.into_l7_response()), close)
            }
            Err(e) => (Err(e), true),
        }
    };

    if should_close {
        lease.mark_closed();
    }
    drop(lease);

    let bytes_rx = receiver.bytes_received as u64;
    let completion = match resp_res {
        Ok(mut l7_resp) => {
            if let Some(post_hooks) = &plan.post_response_hooks {
                velda_plugin::run_post_response_plugins(
                    post_hooks,
                    req_state,
                    h1_req_headers,
                    &mut l7_resp,
                );
            }
            meta.inject_response_headers(&mut l7_resp.headers);
            let _ = responder.send_response(&l7_resp);
            if !receiver.is_end_stream() {
                tokio::spawn(async move { while let Ok(Some(_)) = receiver.recv_chunk().await {} });
            }
            velda_core::InternalStatus::Completed
        }
        Err(e) => {
            tracing::warn!(error = %e, "Failed to read upstream HTTP/1.1 response");
            let mut err_resp = L7Response::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            let _ = responder.send_response(&err_resp);
            if !receiver.is_end_stream() {
                tokio::spawn(async move { while let Ok(Some(_)) = receiver.recv_chunk().await {} });
            }
            velda_core::InternalStatus::UpstreamError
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve_h2(
    req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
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

    let pipe_res = async {
        let is_head = req_head.method == http::Method::HEAD;
        let (response_fut, mut send_stream) = client
            .send_request(
                req_head.method.clone(),
                req_head.uri.clone(),
                req_head.headers.clone(),
                false,
            )
            .await?;

        let coalesce_limit =
            (config.initial_stream_window_size as usize / 2).clamp(16_384, 131_072);

        let mut response_fut = std::pin::pin!(response_fut);
        let mut early_response = None;
        let mut sent_end_stream = false;

        'upload: while !receiver.is_end_stream() {
            let chunk_opt = tokio::select! {
                resp = &mut response_fut => {
                    early_response = Some(resp?);
                    break 'upload;
                }
                res = receiver.recv_coalesced_chunk(coalesce_limit) => res?,
            };

            let Some(chunk) = chunk_opt else {
                break 'upload;
            };
            if chunk.is_empty() {
                if receiver.is_end_stream() {
                    break 'upload;
                }
                continue;
            }

            let is_last = receiver.is_end_stream();
            tokio::select! {
                resp = &mut response_fut => {
                    early_response = Some(resp?);
                    break 'upload;
                }
                res = send_stream.send_chunk(chunk, is_last) => {
                    res?;
                }
            }
            if is_last {
                sent_end_stream = true;
                break 'upload;
            }
        }

        let mut response = match early_response {
            Some(resp) => resp,
            None => {
                if !sent_end_stream {
                    let _ = send_stream.send_data(Bytes::new(), true);
                }
                response_fut.await?
            }
        };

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
                "Upstream returned text/event-stream (SSE) on client-only streaming route".into(),
            ));
        }

        let is_no_body_status = response.status.is_informational()
            || response.status == StatusCode::NO_CONTENT
            || response.status == StatusCode::NOT_MODIFIED;

        let resp_body = if is_head || is_no_body_status || response.body.is_end_stream() {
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
            velda_plugin::run_post_response_plugins(
                post_hooks,
                req_state,
                &req_head.headers,
                &mut resp,
            );
        }
        meta.inject_response_headers(&mut resp.headers);
        responder.send_response(&resp)?;
        let rx_bytes = receiver.bytes_received as u64;
        if !receiver.is_end_stream() {
            tokio::spawn(async move { while let Ok(Some(_)) = receiver.recv_chunk().await {} });
        }
        Ok::<u64, Http2Outcome>(rx_bytes)
    }
    .await;

    let (bytes_rx, completion) = match pipe_res {
        Ok(rx) => (rx, velda_core::InternalStatus::Completed),
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/2 upstream client-stream pipe failed"
            );
            if responder.last_status == 0 {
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
            }
            (0, velda_core::InternalStatus::UpstreamError)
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
    sanitize_headers(&mut req_head.headers);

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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(client.target());

    let (first_chunk, mut is_fin) = match receiver
        .recv_coalesced_chunk(upstream.config.stream_receive_window as usize)
        .await
    {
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
                "Failed to open HTTP/3 progressive request stream"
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

    let mut response_rx = std::pin::pin!(response_rx);
    let mut early_resp = None;

    if !is_fin {
        let coalesce_limit = (upstream.config.max_body_size / 32).clamp(65_536, 262_144);
        'upload: while !receiver.is_end_stream() {
            tokio::select! {
                early = &mut response_rx => {
                    early_resp = Some(early);
                    break 'upload;
                }
                res = receiver.recv_coalesced_chunk(coalesce_limit) => {
                    match res {
                        Ok(Some(chunk)) => {
                            let chunk_fin = receiver.is_end_stream();
                            if !chunk.is_empty() && sender.send_chunk_fin(chunk, chunk_fin).await.is_err() {
                                tracing::warn!("Failed to stream DATA chunk to HTTP/3 upstream");
                                let err_resp = L7Response::from_bytes(
                                    StatusCode::BAD_GATEWAY,
                                    b"502 Bad Gateway: upstream stream disconnected\n".to_vec(),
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
                            if chunk_fin {
                                is_fin = true;
                                break 'upload;
                            }
                        }
                        Ok(None) => break 'upload,
                        Err(_) => {
                            return PipeOutcome::http(
                                responder.last_status,
                                receiver.bytes_received as u64,
                                responder.last_bytes_tx,
                                upstream_addr,
                                velda_core::InternalStatus::ClientCanceled,
                            );
                        }
                    }
                }
            }
        }
        if !is_fin && early_resp.is_none() {
            let _ = sender.finish().await;
        }
    }

    let mut resp_stream = match early_resp {
        Some(res) => match res {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "Upstream HTTP/3 stream returned error");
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
            Err(_) => {
                let err_resp = L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    b"502 Bad Gateway: upstream stream disconnected\n".to_vec(),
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
        },
        None => match response_rx.await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "Upstream HTTP/3 stream returned error");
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
            Err(_) => {
                let err_resp = L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    b"502 Bad Gateway: upstream stream disconnected\n".to_vec(),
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
        },
    };

    let max_body = upstream.config.max_body_size;
    let mut resp_body = BytesMut::new();
    while let Some(chunk_res) = resp_stream.next_chunk().await {
        match chunk_res {
            Ok(chunk) => {
                if resp_body.len() + chunk.len() > max_body {
                    tracing::warn!("HTTP/3 upstream response exceeded max_body_size");
                    let err_resp = L7Response::from_bytes(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        b"413 Payload Too Large\n".to_vec(),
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
                resp_body.extend_from_slice(&chunk);
            }
            Err(e) => {
                tracing::warn!(error = %e, "Error reading response chunk from HTTP/3 upstream");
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
        }
    }

    let body = if resp_body.is_empty() {
        velda_core::Body::Empty
    } else {
        velda_core::Body::Bytes(resp_body.freeze())
    };

    let mut resp = L7Response::new(
        resp_stream.status,
        http::Version::HTTP_2,
        resp_stream.headers,
        body,
    );
    if let Some(post_hooks) = &plan.post_response_hooks {
        velda_plugin::run_post_response_plugins(
            post_hooks,
            req_state,
            &req_head.headers,
            &mut resp,
        );
    }
    meta.inject_response_headers(&mut resp.headers);
    let _ = responder.send_response(&resp);
    let bytes_rx = receiver.bytes_received as u64;
    if !receiver.is_end_stream() {
        tokio::spawn(async move { while let Ok(Some(_)) = receiver.recv_chunk().await {} });
    }
    PipeOutcome::http(
        responder.last_status,
        bytes_rx,
        responder.last_bytes_tx,
        upstream_addr,
        velda_core::InternalStatus::Completed,
    )
}
