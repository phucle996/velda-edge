use std::sync::Arc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use tokio::io::{AsyncRead, AsyncWrite};
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::{Http1BodyFraming, Http1ServerRequestHead};
use velda_http1::server::response::{Http1ServerResponse, Http1ServerResponseHead};
use velda_http1::wire::{send_chunk, send_chunked_end, send_coalesced_chunks};
use velda_http2::config::Http2Config;

use crate::pipeline::DownstreamMeta;
use crate::upstream::Http2Upstream;

pub async fn serve<IO>(
    conn: &mut Http1ServerConnection<IO>,
    mut req_head: Http1ServerRequestHead,
    framing: Http1BodyFraming,
    upstream: &Arc<Http2Upstream>,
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

    let body = match conn.read_body(framing).await {
        Ok(b) => b,
        Err(Http1Outcome::Timeout) => {
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::REQUEST_TIMEOUT,
                b"408 Request Timeout: client body read idle timeout exceeded\n".to_vec(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::Timeout);
        }
        Err(e) => {
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_REQUEST,
                format!("400 Bad Request: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(e);
        }
    };

    let body_bytes = body.to_bytes();

    let h2_config = Http2Config::auto();

    // 5. Acquire upstream multiplexed connection
    let (client, lease) = match upstream.acquire(&h2_config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 connection"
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
    conn.last_upstream_ip = lease.endpoint.0;
    conn.last_upstream_port_be = lease.endpoint.1;

    let scheme = if upstream.is_tls() { "https" } else { "http" };
    let authority = req_head
        .headers
        .get(http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| req_head.uri.host())
        .unwrap_or(upstream.target_host());
    let path_and_query = req_head
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let uri = http::Uri::builder()
        .scheme(scheme)
        .authority(authority)
        .path_and_query(path_and_query)
        .build()
        .unwrap_or_else(|_| req_head.uri.clone());

    let has_body = !body_bytes.is_empty();
    let (response_future, mut send_stream) = match client
        .send_request(
            req_head.method.clone(),
            uri,
            req_head.headers.clone(),
            !has_body,
        )
        .await
    {
        Ok(parts) => parts,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to initiate HTTP/2 stream to upstream"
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

    if has_body && let Err(e) = send_stream.send_data(body_bytes, true) {
        tracing::warn!(error = %e, "Failed to send request body data on HTTP/2 stream");
        let err_resp = Http1ServerResponse::from_bytes(
            StatusCode::BAD_GATEWAY,
            b"502 Bad Gateway: failed to transmit body\n".to_vec(),
        );
        conn.close_requested = true;
        let _ = conn.send_response(&err_resp).await;
        return Err(Http1Outcome::ConnectionClosed);
    }

    let mut response = match response_future.await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "Upstream HTTP/2 response header read failed");
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::ConnectionClosed);
        }
    };

    let mut headers = response.headers;
    if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
        headers.insert_bypass(crate::pipeline::X_REQUEST_ID, req_id.clone());
    }
    let mut status = response.status;
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp = velda_core::L7Response::new(
            status,
            http::Version::HTTP_11,
            headers,
            velda_core::Body::Empty,
        );
        velda_plugin::run_post_response_plugins(
            post_hooks,
            req_state,
            &req_head.headers,
            &mut l7_resp,
        );
        status = l7_resp.status;
        headers = l7_resp.headers;
    }
    meta.inject_response_headers(&mut headers);
    let resp_head = Http1ServerResponseHead::new(status, http::Version::HTTP_11, headers);

    let first_chunk_opt = match response.body.recv_chunk().await {
        Ok(opt) => opt,
        Err(e) => {
            tracing::debug!(error = %e, "Error reading HTTP/2 response stream chunk");
            return Err(Http1Outcome::ConnectionClosed);
        }
    };

    match first_chunk_opt {
        None => {
            let _close = conn.send_head_coalesced(&resp_head, None, true).await?;
            return Ok(());
        }
        Some(first_chunk) => {
            let is_terminated = response.body.is_end_stream()
                || matches!(response.body.try_recv_chunk(), Ok(Some(None)));

            let _close = conn
                .send_head_coalesced(&resp_head, Some(&first_chunk), is_terminated)
                .await?;
            if is_terminated {
                return Ok(());
            }
        }
    }

    let mut chunk_batch: [bytes::Bytes; 16] = Default::default();

    loop {
        let first_chunk = match response.body.recv_chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                tracing::debug!(error = %e, "Error reading HTTP/2 response stream chunk");
                return Err(Http1Outcome::ConnectionClosed);
            }
        };

        chunk_batch[0] = first_chunk;
        let mut count = 1;
        let mut batch_bytes = chunk_batch[0].len();
        let mut reached_eof = response.body.is_end_stream();

        while !reached_eof && count < 16 && batch_bytes < 131_072 {
            match response.body.try_recv_chunk() {
                Ok(Some(Some(next_chunk))) => {
                    batch_bytes += next_chunk.len();
                    chunk_batch[count] = next_chunk;
                    count += 1;
                }
                Ok(Some(None)) => {
                    reached_eof = true;
                    break;
                }
                Ok(None) => break,
                Err(e) => {
                    tracing::debug!(error = %e, "Error reading opportunistic HTTP/2 chunk");
                    return Err(Http1Outcome::ConnectionClosed);
                }
            }
        }

        let send_res = if count == 1 {
            send_chunk(&mut conn.stream, &chunk_batch[0]).await
        } else {
            send_coalesced_chunks(&mut conn.stream, &chunk_batch[..count]).await
        };

        if let Err(e) = send_res {
            tracing::debug!(error = %e, "Downstream client disconnected during streaming");
            return Err(Http1Outcome::ConnectionClosed);
        }
        conn.last_bytes_tx += batch_bytes as u64;

        if reached_eof {
            break;
        }
    }

    send_chunked_end(&mut conn.stream).await?;

    Ok(())
}
