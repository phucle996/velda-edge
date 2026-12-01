//! # Pipeline Strategy: `buffered_h1_h1`
//! ## L7 HTTP/1.1 Downstream ---> L7 HTTP/1.1 Upstream (Buffered Request-Response)
//!
//! ```text
//! [ Downstream Client (H1) ]          [ Velda Worker (Local Core) ]          [ Upstream Backend (H1) ]
//!            │                                      │                                    │
//!            │── 1. Request Head (Expect: 100) ────►│                                    │
//!            │◄─ 2. 100 Continue (unblock) ─────────┤                                    │
//!            │── 3. Body Stream (into RAM slab) ───►│ ──► [ RAM Slab Pool ]              │
//!            │                                      │     (Backend socket NOT leased!)   │
//!            │                                      │                                    │
//!            │                                      │── 4. acquire() ───────────────────►│ (Lease pooled socket)
//!            │                                      │── 5. Request Head + Body ─────────►│
//!            │                                      │◄─ 6. Response Head + Framing ──────┤
//!            │                                      │◄─ 7. Response Body Stream ─────────┤
//!            │                                      │                                    │
//!            │                                      ├── 8. Run Post-Response Plugins     │
//!            │                                      │── 9. DROP UPSTREAM LEASE ─────────►│ (Socket returned to pool!)
//!            │◄─ 10. writev [ Head + Body ] ────────┤                                    │
//!            ▼                                      ▼                                    ▼
//! ```
//!
//! ### Microarchitectural Invariants:
//! - **Anti-Slowloris**: Downstream body 100% buffered into RAM before upstream lease.
//! - **Early Lease Drop**: Upstream socket released back to pool BEFORE downstream writev begins.
//! - **Zero-Copy Egress**: Vectored write (`write_vectored`) transmits response head + body in 1 syscall.
//! - **1-Shot Self-Healing**: Transparently retries on a fresh connection if leased pooled socket is stale.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use bytes::BytesMut;
use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use velda_http1::client::header::sanitize_headers;
use velda_http1::client::request::send_request_parts;
use velda_http1::client::response::{Http1ClientResponseHead, read_response_head};
use velda_http1::config::Http1Config;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::{Http1BodyFraming, Http1ServerRequest, Http1ServerRequestHead};
use velda_http1::server::response::{Http1ServerResponse, is_connection_close};

use crate::pipeline::DownstreamMeta;
use crate::upstream::{Http1Upstream, LeaseGuard};

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[inline(never)]
fn read_nonempty_request_body<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    req_head: &'a mut Http1ServerRequestHead,
    framing: Http1BodyFraming,
    meta: &'a DownstreamMeta,
) -> Pin<Box<dyn Future<Output = Result<velda_core::Body, Http1Outcome>> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        if req_head.is_expect_100_continue() {
            if let Err(e) = conn.send_100_continue().await {
                tracing::debug!(error = %e, "Failed to send 100 Continue downstream");
                return Err(e);
            }
            req_head
                .headers
                .remove_prehashed(&velda_http1::simd::H1_KEY_EXPECT);
            req_head
                .headers
                .clear_proto_mask_bits(velda_http1::simd::H1_BIT_EXPECT);
        }

        match conn
            .read_body_into_slab(framing, Some(&meta.slab_pool))
            .await
        {
            Ok(b) => Ok(b),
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
                Err(Http1Outcome::Timeout)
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
                Err(e)
            }
        }
    })
}

#[cold]
#[inline(never)]
fn send_buffered_error<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    status: StatusCode,
    body: Vec<u8>,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        let err_resp = Http1ServerResponse::from_bytes(status, body).with_header(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        conn.close_requested = true;
        let _ = conn.send_response(&err_resp).await;
    })
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn retry_stale_exchange<'a, 'g>(
    upstream: &'a Http1Upstream,
    lease_guard: &'g mut LeaseGuard<'a>,
    fresh_endpoint: &'g mut Option<(u128, u16)>,
    req: &'g Http1ServerRequest,
    upstream_write_buf: &'g mut BytesMut,
    upstream_read_buf: &'g mut BytesMut,
    cfg: &'g Http1Config,
    original_err: Http1Outcome,
) -> BoxFuture<'g, Result<(Http1ClientResponseHead, Http1BodyFraming), Http1Outcome>> {
    Box::pin(async move {
        tracing::debug!(
            upstream = %upstream.id(),
            "Stale pooled HTTP/1.1 connection detected; self-healing with fresh connection"
        );
        match upstream.acquire_fresh().await {
            Ok(mut fresh_lease) => {
                *fresh_endpoint = Some(fresh_lease.endpoint);
                let retry_res = async {
                    send_request_parts(
                        &req.method,
                        &req.uri,
                        &req.headers,
                        &req.body,
                        &mut *fresh_lease,
                        upstream_write_buf,
                    )
                    .await?;
                    read_response_head(&mut *fresh_lease, upstream_read_buf, cfg).await
                }
                .await;
                match retry_res {
                    Ok(head_and_framing) => {
                        lease_guard.replace(fresh_lease);
                        Ok(head_and_framing)
                    }
                    Err(retry_err) => {
                        fresh_lease.mark_closed();
                        Err(retry_err)
                    }
                }
            }
            Err(fresh_err) => {
                tracing::warn!(
                    error = %fresh_err,
                    upstream = %upstream.id(),
                    "Failed to acquire fresh connection for self-healing retry"
                );
                Err(original_err)
            }
        }
    })
}

#[inline(never)]
fn read_remaining_response_body<'a>(
    lease_guard: &'a mut LeaseGuard<'_>,
    upstream_read_buf: &'a mut BytesMut,
    resp_framing: Http1BodyFraming,
    max_body_size: usize,
) -> BoxFuture<'a, Result<(usize, Option<bytes::Bytes>), Http1Outcome>> {
    Box::pin(async move {
        match resp_framing {
            Http1BodyFraming::Empty => Ok((0, None)),
            Http1BodyFraming::ContentLength(len) => {
                if len > max_body_size {
                    return Err(Http1Outcome::PayloadTooLarge(len));
                }
                if upstream_read_buf.len() < len {
                    let needed = len - upstream_read_buf.len();
                    upstream_read_buf.reserve(needed);
                    while upstream_read_buf.len() < len {
                        let n = lease_guard
                            .read_buf(upstream_read_buf)
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                        if n == 0 {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream response body: premature connection close".into(),
                            ));
                        }
                    }
                }
                Ok((len, None))
            }
            Http1BodyFraming::Chunked => loop {
                match velda_http1::wire::parse_chunked_body(upstream_read_buf, max_body_size)? {
                    Some((_consumed, body)) => {
                        let bytes = body.to_bytes();
                        return Ok((bytes.len(), Some(bytes)));
                    }
                    None => {
                        let n = lease_guard
                            .read_buf(upstream_read_buf)
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                        if n == 0 {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream chunked response body: premature connection close".into(),
                            ));
                        }
                    }
                }
            },
        }
    })
}

/// Serves a buffered HTTP/1.1 request-response transaction forwarded to an HTTP/1.1 backend.
pub async fn serve<IO>(
    conn: &mut Http1ServerConnection<IO>,
    mut req_head: Http1ServerRequestHead,
    framing: Http1BodyFraming,
    upstream: &Arc<Http1Upstream>,
    meta: &DownstreamMeta,
    req_state: &velda_core::RequestState,
    plan: &velda_plugin::RoutePluginPlan,
) -> Result<(), Http1Outcome>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    // 1-3. Empty body fast-path (GET/HEAD/DELETE) executes synchronously with 0 .await;
    // non-empty uploads & Expect: 100-continue isolate their async frames into a boxed helper.
    let body = if framing == Http1BodyFraming::Empty {
        velda_core::Body::Empty
    } else {
        read_nonempty_request_body(conn, &mut req_head, framing, meta).await?
    };

    // 4. Acquire pooled HTTP/1.1 upstream connection (sync fast-path when pool hits)
    let upstream_lease = match upstream.try_acquire_pooled() {
        Some(lease) => lease,
        None => match upstream.acquire().await {
            Ok(lease) => lease,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    upstream = %upstream.id(),
                    "Failed to acquire upstream HTTP/1.1 connection"
                );
                send_buffered_error(
                    conn,
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .await;
                return Err(Http1Outcome::ConnectionClosed);
            }
        },
    };
    conn.last_upstream_ip = upstream_lease.endpoint.0;
    conn.last_upstream_port_be = upstream_lease.endpoint.1;

    let cfg = *conn.config();
    let req_timeout = upstream.request_timeout();
    let mut req = Http1ServerRequest {
        method: req_head.method,
        uri: req_head.uri,
        version: req_head.version,
        headers: req_head.headers,
        body,
    };
    sanitize_headers(&mut req.headers);

    // 5. Execute full Upstream transaction guarded by an authoritative end-to-end deadline
    let mut lease_guard = LeaseGuard::new(upstream_lease);
    let mut fresh_endpoint = None;
    let upstream_write_buf = &mut conn.upstream_write_buf;
    let upstream_read_buf = &mut conn.upstream_read_buf;
    let req_sleep = &mut conn.req_sleep;
    let req_deadline_sec = &mut conn.req_deadline_sec;
    let upstream_exchange = async {
        // Send request and read response head with cold-isolated retry on stale pooled connection
        let first_res = {
            send_request_parts(
                &req.method,
                &req.uri,
                &req.headers,
                &req.body,
                &mut *lease_guard,
                upstream_write_buf,
            )
            .await?;
            read_response_head(&mut *lease_guard, upstream_read_buf, &cfg).await
        };
        let (mut resp_head, resp_framing) = match first_res {
            Ok(head_and_framing) => head_and_framing,
            Err(e) if lease_guard.is_reused() && e.is_stale_connection() => {
                retry_stale_exchange(
                    upstream,
                    &mut lease_guard,
                    &mut fresh_endpoint,
                    &req,
                    upstream_write_buf,
                    upstream_read_buf,
                    &cfg,
                    e,
                )
                .await?
            }
            Err(e) => return Err(e),
        };

        sanitize_headers(&mut resp_head.headers);
        if let Some(req_id) = req
            .headers
            .get_prehashed(&velda_http1::simd::H1_KEY_X_REQUEST_ID)
        {
            let resp_mask = resp_head.headers.proto_mask();
            if velda_http1::simd::h1_is_indexed(resp_mask)
                && (resp_mask & velda_http1::simd::H1_BIT_X_REQUEST_ID) == 0
            {
                resp_head.headers.push_prehashed(
                    velda_http1::simd::KEY_X_REQUEST_ID,
                    crate::pipeline::X_REQUEST_ID,
                    req_id.clone(),
                );
                resp_head
                    .headers
                    .set_proto_mask_bits(velda_http1::simd::H1_BIT_X_REQUEST_ID);
            } else {
                resp_head
                    .headers
                    .insert_prehashed(&velda_http1::simd::H1_KEY_X_REQUEST_ID, req_id.clone());
            }
        }

        // 6. Validate that upstream does not violate buffered mode invariant
        if velda_http1::simd::h1_has_bit(
            resp_head.headers.proto_mask(),
            velda_http1::simd::H1_BIT_CONTENT_TYPE,
        ) && let Some(content_type) = resp_head
            .headers
            .get_prehashed(&velda_http1::simd::H1_KEY_CONTENT_TYPE)
            && content_type
                .as_bytes()
                .windows(b"text/event-stream".len())
                .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
        {
            return Err(Http1Outcome::StreamingViolation(
                "Upstream returned text/event-stream (SSE), but server streaming is disabled on this listener"
                    .into(),
            ));
        }

        // 7. Read bounded response body: synchronous fast-path when entire body arrived in initial head read
        let (body_len, decoded_chunk_bytes) = match resp_framing {
            Http1BodyFraming::Empty => (0, None),
            Http1BodyFraming::ContentLength(len)
                if len <= cfg.max_body_size && upstream_read_buf.len() >= len =>
            {
                (len, None)
            }
            Http1BodyFraming::Chunked => {
                resp_head
                    .headers
                    .remove_prehashed(&velda_http1::simd::H1_KEY_TRANSFER_ENCODING);
                resp_head
                    .headers
                    .clear_proto_mask_bits(velda_http1::simd::H1_BIT_TRANSFER_ENCODING);
                read_remaining_response_body(
                    &mut lease_guard,
                    upstream_read_buf,
                    resp_framing,
                    cfg.max_body_size,
                )
                .await?
            }
            _ => {
                read_remaining_response_body(
                    &mut lease_guard,
                    upstream_read_buf,
                    resp_framing,
                    cfg.max_body_size,
                )
                .await?
            }
        };

        Ok((resp_head, body_len, decoded_chunk_bytes))
    };

    let exchange_res = velda_http1::server::connection::run_with_conn_timeout(
        req_sleep,
        req_deadline_sec,
        req_timeout,
        upstream_exchange,
    )
    .await;
    if let Some(ep) = fresh_endpoint {
        conn.last_upstream_ip = ep.0;
        conn.last_upstream_port_be = ep.1;
    }
    let (mut resp_head, body_len, decoded_chunk_bytes) = match exchange_res {
        Some(Ok(res)) => res,
        Some(Err(e)) => return Err(e),
        None => {
            tracing::warn!(
                upstream = %upstream.id(),
                timeout_ms = req_timeout.as_millis(),
                "Upstream transaction deadline exceeded"
            );
            send_buffered_error(
                conn,
                StatusCode::GATEWAY_TIMEOUT,
                b"504 Gateway Timeout: upstream request timeout exceeded\n".to_vec(),
            )
            .await;
            return Err(Http1Outcome::Timeout);
        }
    };

    // Upstream exchange succeeded completely: commit clean lease for reuse!
    let upstream_lease = lease_guard.commit();

    let is_head = req.method == http::Method::HEAD;
    let is_no_body_status = resp_head.status.is_informational()
        || resp_head.status == http::StatusCode::NO_CONTENT
        || resp_head.status == http::StatusCode::NOT_MODIFIED;

    // 8. Align response version with downstream request
    if req.version == http::Version::HTTP_10 {
        resp_head.version = http::Version::HTTP_10;
    }

    // Execute post-response plugins if attached to this route (0 overhead if None)
    let transformed_body: Option<bytes::Bytes> = if let Some(post_hooks) = &plan.post_response_hooks
    {
        // Enforce Payload Plugin Invariant:
        // If route has response plugins requiring payload access (e.g. http_cache_store, response_compression),
        // supply genuine payload slice; otherwise pass Body::Empty for 100% Zero-Copy fast-path.
        let initial_body = if plan.is_response_payload_passthrough()
            || is_head
            || is_no_body_status
            || body_len == 0
        {
            velda_core::Body::Empty
        } else if let Some(b) = &decoded_chunk_bytes {
            velda_core::Body::Bytes(b.clone())
        } else {
            velda_core::Body::Bytes(bytes::Bytes::copy_from_slice(
                &conn.upstream_read_buf[..body_len],
            ))
        };

        let mut l7_resp = velda_core::L7Response::new(
            resp_head.status,
            resp_head.version,
            std::mem::take(&mut resp_head.headers),
            initial_body,
        );
        velda_plugin::run_post_response_plugins(post_hooks, req_state, &req.headers, &mut l7_resp);
        resp_head.status = l7_resp.status;
        resp_head.headers = l7_resp.headers;
        if l7_resp.body.is_empty() {
            None
        } else {
            Some(l7_resp.body.to_bytes())
        }
    } else {
        None
    };

    meta.inject_response_headers(&mut resp_head.headers);

    let is_no_body = is_head || is_no_body_status;
    let actual_body_len = if is_no_body {
        0
    } else if let Some(b) = &transformed_body {
        b.len()
    } else {
        body_len
    };
    let force_close = conn.close_requested || is_connection_close(&resp_head.headers);

    // 9. Encode response head into downstream write_buf with authoritative request ID invariant
    conn.write_buf.clear();
    conn.encode_head(
        resp_head.version,
        resp_head.status,
        &resp_head.headers,
        Some(actual_body_len),
        force_close,
    );

    // 10. DROP UPSTREAM LEASE IMMEDIATELY before starting downstream transmission!
    // Returning the connection to the pool early eliminates pool starvation under high concurrency.
    drop(upstream_lease);

    // 11. Zero-Copy Vectored Write downstream (writev)
    // Directly transmits headers (conn.write_buf) and body without
    // any intermediate memcpy or buffer reallocation on the hot path.
    if !is_no_body && actual_body_len > 0 {
        let (mut b1, mut b2) = if let Some(b) = &transformed_body {
            (&conn.write_buf[..], &b[..])
        } else if let Some(b) = &decoded_chunk_bytes {
            (&conn.write_buf[..], &b[..])
        } else {
            (&conn.write_buf[..], &conn.upstream_read_buf[..body_len])
        };
        while !b1.is_empty() || !b2.is_empty() {
            let bufs = [std::io::IoSlice::new(b1), std::io::IoSlice::new(b2)];
            let bufs_slice = if b1.is_empty() { &bufs[1..] } else { &bufs[..] };
            let n = conn
                .stream
                .write_vectored(bufs_slice)
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            if n == 0 {
                return Err(Http1Outcome::ConnectionClosed);
            }
            if n < b1.len() {
                b1 = &b1[n..];
            } else {
                let rem = n - b1.len();
                b1 = &[];
                b2 = &b2[rem..];
            }
        }
        conn.upstream_read_buf.clear();
        conn.last_bytes_tx += actual_body_len as u64;
    } else {
        conn.upstream_read_buf.clear();
        conn.stream
            .write_all(&conn.write_buf)
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
    }
    conn.write_buf.clear();
    conn.recycle_transaction_buffers();

    if force_close {
        conn.close_requested = true;
    }

    Ok(())
}
