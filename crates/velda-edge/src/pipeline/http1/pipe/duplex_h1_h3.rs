use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::{Http1BodyFraming, Http1ServerRequestHead};
use velda_http1::server::response::{
    HeadEncodeOptions, Http1ServerResponse, encode_head, send_chunked_head,
};
use velda_http1::wire::{ProgressiveChunkDecoder, send_chunk, send_chunked_end};
use velda_http3::config::Http3Config;
use velda_http3::headers::sanitize_headers;

use crate::pipeline::DownstreamMeta;
use crate::upstream::Http3Upstream;

pub async fn serve<IO>(
    conn: &mut Http1ServerConnection<IO>,
    mut req_head: Http1ServerRequestHead,
    framing: Http1BodyFraming,
    upstream: &Arc<Http3Upstream>,
    meta: &DownstreamMeta,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> Result<(), Http1Outcome>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if req_head.is_expect_100_continue() && framing != Http1BodyFraming::Empty {
        if let Err(e) = conn.send_100_continue().await {
            tracing::debug!(error = %e, "Failed to send 100 Continue downstream");
            return Err(e);
        }
        req_head.headers.remove(http::header::EXPECT);
    }

    sanitize_headers(&mut req_head.headers);

    let h3_config = Http3Config::auto();

    // 4. Acquire pooled HTTP/3 client before upload begins
    let (client, lease) = match upstream.acquire(&h3_config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 client for duplex stream"
            );
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::ConnectionClosed);
        }
    };
    let (__u_ip, __u_port) = client.target();
    conn.last_upstream_ip = __u_ip;
    conn.last_upstream_port_be = __u_port;

    if framing != Http1BodyFraming::Empty {
        const INITIAL_MAX_COALESCE: usize = 131072;
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        while conn.read_buf.len() < INITIAL_MAX_COALESCE {
            if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < 65536 {
                conn.read_buf.reserve(65536);
            }
            let mut read_buf = tokio::io::ReadBuf::uninit(conn.read_buf.spare_capacity_mut());
            match tokio::io::AsyncRead::poll_read(
                std::pin::Pin::new(&mut conn.stream),
                &mut cx,
                &mut read_buf,
            ) {
                std::task::Poll::Ready(Ok(())) if !read_buf.filled().is_empty() => {
                    let n = read_buf.filled().len();
                    unsafe {
                        let new_len = conn.read_buf.len() + n;
                        conn.read_buf.set_len(new_len);
                    }
                }
                _ => break,
            }
        }
    }

    let mut initial_chunk: Option<bytes::Bytes> = None;
    let mut initial_is_fin = false;
    let mut chunked_decoder = match framing {
        Http1BodyFraming::Chunked => Some(ProgressiveChunkDecoder::new()),
        _ => None,
    };

    match framing {
        Http1BodyFraming::Empty => {
            initial_is_fin = true;
        }
        Http1BodyFraming::Chunked => {
            if let Some(decoder) = chunked_decoder.as_mut() {
                let mut acc = bytes::BytesMut::new();
                while let Some(slice) = decoder.decode_step(&mut conn.read_buf)? {
                    acc.extend_from_slice(&slice);
                    if acc.len() >= 65536 {
                        break;
                    }
                }
                if decoder.is_done() {
                    initial_is_fin = true;
                }
                if !acc.is_empty() {
                    conn.last_bytes_rx += acc.len() as u64;
                    initial_chunk = Some(acc.freeze());
                }
            }
        }
        Http1BodyFraming::ContentLength(total_len) => {
            if !conn.read_buf.is_empty() {
                let chunk_len = conn.read_buf.len().min(total_len);
                conn.last_bytes_rx += chunk_len as u64;
                initial_chunk = Some(conn.read_buf.split_to(chunk_len).freeze());
                initial_is_fin = chunk_len == total_len;
            }
        }
    }

    let mut _lease_guard = Some(lease);
    let (sender, response_rx) = match client
        .open_stream(
            req_head.method.clone(),
            req_head.uri.clone(),
            req_head.headers.clone(),
            initial_chunk.clone(),
            initial_is_fin,
        )
        .await
    {
        Ok(parts) => parts,
        Err(e) if e.is_connection_closed() => {
            if let Some(l) = _lease_guard.take() {
                l.mark_goaway();
            }
            tracing::debug!(
                upstream = %upstream.id(),
                "HTTP/3 connection closed; self-healing with fresh QUIC connection for duplex stream"
            );
            let (fresh_client, fresh_lease) = match upstream.acquire_fresh(&h3_config).await {
                Ok(res) => res,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        upstream = %upstream.id(),
                        "Failed to acquire fresh HTTP/3 connection after stale pooled drop"
                    );
                    let err_resp = Http1ServerResponse::from_bytes(
                        StatusCode::BAD_GATEWAY,
                        format!("502 Bad Gateway: {e}\n").into_bytes(),
                    );
                    conn.close_requested = true;
                    let _ = conn.send_response(&err_resp).await;
                    return Err(Http1Outcome::ConnectionClosed);
                }
            };
            let (__u_ip, __u_port) = fresh_client.target();
            conn.last_upstream_ip = __u_ip;
            conn.last_upstream_port_be = __u_port;
            _lease_guard = Some(fresh_lease);
            match fresh_client
                .open_stream(
                    req_head.method.clone(),
                    req_head.uri.clone(),
                    req_head.headers.clone(),
                    initial_chunk.clone(),
                    initial_is_fin,
                )
                .await
            {
                Ok(parts) => parts,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        upstream = %upstream.id(),
                        "Failed to open HTTP/3 duplex stream on fresh connection"
                    );
                    let err_resp = Http1ServerResponse::from_bytes(
                        StatusCode::BAD_GATEWAY,
                        format!("502 Bad Gateway: {e}\n").into_bytes(),
                    );
                    conn.close_requested = true;
                    let _ = conn.send_response(&err_resp).await;
                    return Err(Http1Outcome::ConnectionClosed);
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to open HTTP/3 duplex stream"
            );
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::ConnectionClosed);
        }
    };

    let (mut client_read, mut client_write) = tokio::io::split(&mut conn.stream);
    let read_buf = &mut conn.read_buf;
    let write_buf = &mut conn.write_buf;
    let should_close = conn.close_requested;
    let last_status = &mut conn.last_status;
    let last_bytes_rx = &mut conn.last_bytes_rx;
    let last_bytes_tx = &mut conn.last_bytes_tx;
    let req_id = req_head
        .headers
        .get(&crate::pipeline::X_REQUEST_ID)
        .cloned();

    let mut body_tee = conn.body_tee.take();
    let upload_finished = AtomicBool::new(initial_is_fin);
    if let Some(ref chunk) = initial_chunk {
        velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
    }
    if initial_is_fin {
        velda_http1::server::connection::tee_end(&mut body_tee);
    }

    let upload_task = async {
        if initial_is_fin {
            upload_finished.store(true, Ordering::Release);
            return Ok::<(), Http1Outcome>(());
        }

        match framing {
            Http1BodyFraming::Chunked => {
                let mut decoder = chunked_decoder.unwrap_or_default();
                const TARGET_RESERVE: usize = 65536;
                loop {
                    while let Some(chunk) = decoder.decode_step(read_buf)? {
                        *last_bytes_rx += chunk.len() as u64;
                        velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
                        sender
                            .send_chunk(chunk)
                            .await
                            .map_err(|_| Http1Outcome::ConnectionClosed)?;
                    }

                    if decoder.is_done() {
                        upload_finished.store(true, Ordering::Release);
                        break;
                    }

                    if read_buf.capacity().saturating_sub(read_buf.len()) < TARGET_RESERVE {
                        read_buf.reserve(TARGET_RESERVE);
                    }
                    let n = client_read
                        .read_buf(read_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                    if n == 0 {
                        if decoder.is_done() {
                            upload_finished.store(true, Ordering::Release);
                            break;
                        } else {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading chunked body".into(),
                            ));
                        }
                    }
                }
            }
            Http1BodyFraming::ContentLength(total_len) => {
                const COALESCE_TARGET: usize = 262144;
                let initial_len = initial_chunk.as_ref().map(|c| c.len()).unwrap_or(0);
                let mut remaining = total_len.saturating_sub(initial_len);
                while remaining > 0 {
                    let available = read_buf.len();
                    if available > 0 {
                        if available >= COALESCE_TARGET || available >= remaining {
                            let chunk_len = available.min(remaining);
                            let chunk = read_buf.split_to(chunk_len).freeze();
                            remaining = remaining.saturating_sub(chunk_len);
                            *last_bytes_rx += chunk_len as u64;
                            velda_http1::server::connection::tee_chunk(
                                &mut body_tee,
                                chunk.clone(),
                            );
                            sender
                                .send_chunk(chunk)
                                .await
                                .map_err(|_| Http1Outcome::ConnectionClosed)?;
                            continue;
                        }

                        let needed = COALESCE_TARGET.min(remaining).saturating_sub(available);
                        if read_buf.capacity().saturating_sub(read_buf.len()) < needed {
                            read_buf.reserve(needed);
                        }

                        let n = client_read
                            .read_buf(read_buf)
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                        if n == 0 {
                            let chunk_len = read_buf.len().min(remaining);
                            if chunk_len > 0 {
                                let chunk = read_buf.split_to(chunk_len).freeze();
                                *last_bytes_rx += chunk_len as u64;
                                velda_http1::server::connection::tee_chunk(
                                    &mut body_tee,
                                    chunk.clone(),
                                );
                                sender
                                    .send_chunk(chunk)
                                    .await
                                    .map_err(|_| Http1Outcome::ConnectionClosed)?;
                            }
                            break;
                        }
                        continue;
                    }

                    let to_read = COALESCE_TARGET.min(remaining);
                    if read_buf.capacity().saturating_sub(read_buf.len()) < to_read {
                        read_buf.reserve(to_read);
                    }

                    let n = client_read
                        .read_buf(read_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                    if n == 0 {
                        break;
                    }
                }
                if remaining == 0 {
                    upload_finished.store(true, Ordering::Release);
                }
            }
            Http1BodyFraming::Empty => {
                upload_finished.store(true, Ordering::Release);
            }
        }

        if upload_finished.load(Ordering::Acquire) {
            velda_http1::server::connection::tee_end(&mut body_tee);
        }
        let _ = sender.finish().await;
        Ok::<(), Http1Outcome>(())
    };

    let download_task = async {
        let mut resp_stream = match response_rx.await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "Upstream HTTP/3 duplex stream failed");
                return Err(Http1Outcome::ConnectionClosed);
            }
            Err(_) => return Err(Http1Outcome::ConnectionClosed),
        };

        let mut resp_headers = std::mem::take(&mut resp_stream.headers);
        if let Some(ref rid) = req_id {
            resp_headers.insert_bypass(crate::pipeline::X_REQUEST_ID, rid.clone());
        }

        let mut resp_status = resp_stream.status;
        if let Some(post_hooks) = &plan.post_response_hooks {
            let mut l7_resp = velda_core::L7Response::new(
                resp_status,
                http::Version::HTTP_11,
                resp_headers,
                velda_core::Body::Empty,
            );
            velda_plugin::run_post_response_plugins(
                post_hooks,
                req_state,
                &req_head.headers,
                &mut l7_resp,
            );
            resp_status = l7_resp.status;
            resp_headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut resp_headers);
        *last_status = resp_status.as_u16();

        let is_no_body_status = resp_status.is_informational()
            || resp_status == http::StatusCode::NO_CONTENT
            || resp_status == http::StatusCode::NOT_MODIFIED;

        if is_no_body_status {
            write_buf.clear();
            encode_head(
                http::Version::HTTP_11,
                resp_status,
                &resp_headers,
                HeadEncodeOptions {
                    body_len: Some(0),
                    force_close: should_close,
                    request_id: req_id.as_ref(),
                },
                write_buf,
            );
            client_write
                .write_all(write_buf)
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            client_write
                .flush()
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            return Ok::<(), Http1Outcome>(());
        }

        let cl_opt = resp_headers
            .get(http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok());

        if let Some(content_len) = cl_opt
            && content_len <= 65536
        {
            let mut body_buf = bytes::BytesMut::with_capacity(content_len);
            while body_buf.len() < content_len {
                match resp_stream.next_chunk().await {
                    Some(Ok(chunk)) => body_buf.extend_from_slice(&chunk),
                    Some(Err(e)) => {
                        tracing::warn!(error = %e, "Error reading response chunk from HTTP/3 upstream");
                        return Err(Http1Outcome::ConnectionClosed);
                    }
                    None => break,
                }
            }
            write_buf.clear();
            encode_head(
                http::Version::HTTP_11,
                resp_status,
                &resp_headers,
                HeadEncodeOptions {
                    body_len: Some(body_buf.len()),
                    force_close: should_close,
                    request_id: req_id.as_ref(),
                },
                write_buf,
            );
            write_buf.extend_from_slice(&body_buf);
            client_write
                .write_all(write_buf)
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            client_write
                .flush()
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            *last_bytes_tx += body_buf.len() as u64;
            return Ok::<(), Http1Outcome>(());
        }

        write_buf.clear();
        send_chunked_head(
            &mut client_write,
            write_buf,
            http::Version::HTTP_11,
            resp_status,
            &resp_headers,
            HeadEncodeOptions {
                body_len: None,
                force_close: should_close,
                request_id: req_id.as_ref(),
            },
        )
        .await?;

        while let Some(chunk_res) = resp_stream.next_chunk().await {
            match chunk_res {
                Ok(chunk) => {
                    send_chunk(&mut client_write, &chunk).await?;
                    *last_bytes_tx += chunk.len() as u64;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Error reading response chunk from HTTP/3 upstream");
                    return Err(Http1Outcome::ConnectionClosed);
                }
            }
        }

        send_chunked_end(&mut client_write).await?;
        client_write
            .flush()
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        Ok::<(), Http1Outcome>(())
    };

    let duplex_res = tokio::try_join!(upload_task, download_task);
    if !upload_finished.load(Ordering::Acquire) {
        conn.close_requested = true;
    }
    duplex_res.map(|_| ())
}
