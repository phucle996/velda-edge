//! Layer 7 HTTP/2 to HTTP/1.1 Client-Streaming Bridge Pipeline.
//!
//! Handles client-streaming uploads (large file uploads, multi-frame data ingestion)
//! by transforming incoming HTTP/2 DATA frames into RFC 9112 `Transfer-Encoding: chunked`
//! byte streams towards the HTTP/1.1 upstream backend.

use std::sync::Arc;

use http::StatusCode;
use http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderValue, TRANSFER_ENCODING};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use velda_core::L7Response;
use velda_http1::server::response::is_connection_close;
use velda_http2::server::request::{Http2ServerRequestHead, Http2StreamReceiver};
use velda_http2::server::response::Http2Responder;

use crate::pipeline::{DownstreamMeta, PipeOutcome};
use crate::upstream::Http1Upstream;

/// Serves a client-streaming HTTP/2 downstream stream bridged to an HTTP/1.1 backend.
pub async fn serve(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    mut responder: Http2Responder,
    meta: Arc<DownstreamMeta>,
    upstream: &Arc<Http1Upstream>,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> PipeOutcome {
    // 1. Ensure mandatory Host header (RFC 9112 §7.1)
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

    // 2. Opportunistically ingest first chunk (up to 262KB)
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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };

    // 4. Decide framing mode towards HTTP/1.1: Content-Length vs Chunked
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

    // 5. Acquire pooled HTTP/1.1 upstream connection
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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = Some(lease.endpoint);

    // 6. Borrow pooled buffers from upstream lease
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

    // 7. Split HTTP/1.1 stream into read and write halves for concurrent execution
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
    // Drop upstream lease immediately to return connection and pooled buffers to upstream pool
    drop(lease);

    let bytes_rx = receiver.bytes_received as u64;
    let completion = match resp_res {
        Ok(mut l7_resp) => {
            // Fast-path guard: Bypasses HeaderWorkspace instantiation & plugin dispatch if route has no hooks.
            // req_head reaches end of life here -> mem::take transfers ownership with zero allocations.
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
    PipeOutcome::http(bytes_rx, responder.last_bytes_tx, upstream_addr, completion)
}
