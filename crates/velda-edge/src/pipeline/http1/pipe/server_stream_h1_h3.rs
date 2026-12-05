use std::sync::Arc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use velda_core::L7Request;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::{Http1BodyFraming, Http1ServerRequestHead};
use velda_http1::server::response::Http1ServerResponse;
use velda_http3::config::Http3Config;
use velda_http3::headers::sanitize_headers;
use velda_http3::outcome::Http3Outcome;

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

    let req_method = req_head.method.clone();

    sanitize_headers(&mut req_head.headers);
    let req_id = req_head
        .headers
        .get(&crate::pipeline::X_REQUEST_ID)
        .cloned();

    let l7_req = L7Request::new(
        req_head.method,
        req_head.uri,
        http::Version::HTTP_3,
        req_head.headers,
        body,
    );

    let h3_config = Http3Config::auto();

    // 6. Acquire pooled HTTP/3 client
    let (client, _lease) = match upstream.acquire(&h3_config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 client"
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

    let mut stream_res = client.send_stream_request(l7_req.clone()).await;
    if let Err(Http3Outcome::ConnectionClosed) = stream_res {
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, _fresh_lease)) = upstream.acquire_fresh(&h3_config).await {
            let (__u_ip, __u_port) = fresh_client.target();
            conn.last_upstream_ip = __u_ip;
            conn.last_upstream_port_be = __u_port;
            stream_res = fresh_client.send_stream_request(l7_req.clone()).await;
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

    let mut resp_headers = std::mem::take(&mut h3_resp.headers);
    if let Some(ref req_id) = req_id {
        resp_headers.insert_bypass(crate::pipeline::X_REQUEST_ID, req_id.clone());
    }

    let mut resp_status = h3_resp.status;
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
            &l7_req.headers,
            &mut l7_resp,
        );
        resp_status = l7_resp.status;
        resp_headers = l7_resp.headers;
    }
    meta.inject_response_headers(&mut resp_headers);

    let is_head = req_method == http::Method::HEAD;
    let is_no_body = resp_status.is_informational()
        || resp_status == StatusCode::NO_CONTENT
        || resp_status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body {
        let server_resp = Http1ServerResponse::new(
            resp_status,
            http::Version::HTTP_11,
            resp_headers,
            velda_core::Body::Empty,
        );
        conn.send_response(&server_resp).await?;
        return Ok(());
    }

    let resp_head = velda_http1::server::response::Http1ServerResponseHead::new(
        resp_status,
        http::Version::HTTP_11,
        resp_headers,
    );
    conn.send_chunked_head(&resp_head).await?;

    let mut chunk_batch: [bytes::Bytes; 16] = Default::default();

    loop {
        let first_chunk = match h3_resp.next_chunk().await {
            Some(Ok(c)) => c,
            Some(Err(e)) => {
                tracing::debug!(error = %e, "Error reading HTTP/3 response stream chunk");
                return Err(Http1Outcome::ConnectionClosed);
            }
            None => break,
        };

        chunk_batch[0] = first_chunk;
        let mut count = 1;
        let mut batch_bytes = chunk_batch[0].len();
        let mut reached_eof = false;

        while count < 16 && batch_bytes < 131_072 {
            match h3_resp.chunk_rx.try_recv() {
                Ok(Ok(next_chunk)) => {
                    batch_bytes += next_chunk.len();
                    chunk_batch[count] = next_chunk;
                    count += 1;
                }
                Ok(Err(e)) => {
                    tracing::debug!(error = %e, "Error reading opportunistic HTTP/3 chunk");
                    return Err(Http1Outcome::ConnectionClosed);
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    reached_eof = true;
                    break;
                }
            }
        }

        let send_res = if count == 1 {
            velda_http1::wire::send_chunk(&mut conn.stream, &chunk_batch[0]).await
        } else {
            velda_http1::wire::send_coalesced_chunks(&mut conn.stream, &chunk_batch[..count]).await
        };

        if let Err(e) = send_res {
            tracing::debug!(
                error = %e,
                "Downstream client disconnected during HTTP/3 server response streaming"
            );
            return Err(Http1Outcome::ConnectionClosed);
        }
        conn.last_bytes_tx += batch_bytes as u64;

        if reached_eof {
            break;
        }
    }

    velda_http1::wire::send_chunked_end(&mut conn.stream).await?;
    conn.stream
        .flush()
        .await
        .map_err(velda_http1::Http1Outcome::Io)?;
    conn.compact_buffers();
    Ok(())
}
