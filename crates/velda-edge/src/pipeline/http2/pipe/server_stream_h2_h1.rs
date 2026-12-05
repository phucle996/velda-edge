use std::sync::Arc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use velda_core::L7Response;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::response::is_connection_close;
use velda_http2::server::request::{Http2ServerRequestHead, Http2StreamReceiver};
use velda_http2::server::response::Http2Responder;

use crate::pipeline::{DownstreamMeta, PipeOutcome};
use crate::upstream::Http1Upstream;

pub async fn serve(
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
                receiver.bytes_received as u64,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::BadRequest,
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

    // 3. Acquire pooled HTTP/1.1 upstream connection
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
                bytes_rx,
                responder.last_bytes_tx,
                None,
                velda_core::InternalStatus::UpstreamError,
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
            bytes_rx,
            responder.last_bytes_tx,
            upstream_addr,
            velda_core::InternalStatus::UpstreamError,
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
                    bytes_rx,
                    responder.last_bytes_tx,
                    upstream_addr,
                    velda_core::InternalStatus::UpstreamError,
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
                bytes_rx,
                responder.last_bytes_tx,
                upstream_addr,
                velda_core::InternalStatus::ClientCanceled,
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
        bytes_rx,
        stream_sender.bytes_sent,
        upstream_addr,
        velda_core::InternalStatus::Completed,
    )
}
