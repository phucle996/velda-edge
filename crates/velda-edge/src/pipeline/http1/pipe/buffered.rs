use crate::pipeline::DownstreamMeta;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use crate::upstream::LeaseGuard;
use bytes::Buf;
use bytes::BytesMut;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use velda_core::L7Request;
use velda_http1::client::header::sanitize_headers;
use velda_http1::client::request::send_request_parts;
use velda_http1::client::response::Http1ClientResponseHead;
use velda_http1::client::response::read_response_head;
use velda_http1::config::Http1Config;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::request::Http1ServerRequest;
use velda_http1::server::request::Http1ServerRequestHead;
use velda_http1::server::response::Http1ServerResponse;
use velda_http1::server::response::is_connection_close;
use velda_http2::config::Http2Config;
use velda_http3::config::Http3Config;
use velda_http3::headers::sanitize_headers as sanitize_h3_headers;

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
            .read_body_into_slab(framing, Some((&meta.memory_arena, meta.io_owner)))
            .await
        {
            Ok(b) => Ok(b),
            Err(Http1Outcome::Timeout) => {
                let err_resp = Http1ServerResponse::from_static(
                    StatusCode::REQUEST_TIMEOUT,
                    b"408 Request Timeout: client body read idle timeout exceeded\n",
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
                upstream_read_buf.clear();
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
                    Some((consumed, body)) => {
                        upstream_read_buf.advance(consumed);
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

pub(crate) async fn serve_h1<IO>(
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
    let body = if framing == Http1BodyFraming::Empty {
        velda_core::Body::Empty
    } else {
        read_nonempty_request_body(conn, &mut req_head, framing, meta).await?
    };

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

    let mut lease_guard = LeaseGuard::new(upstream_lease);
    let mut fresh_endpoint = None;
    let upstream_write_buf = &mut conn.upstream_write_buf;
    let upstream_read_buf = &mut conn.upstream_read_buf;
    let req_sleep = &mut conn.timer_sleep;
    let req_deadline_sec = &mut conn.timer_deadline_sec;
    let upstream_exchange = async {
        upstream_read_buf.clear();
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

        let upstream_wants_close =
            resp_head.version == http::Version::HTTP_10 || is_connection_close(&resp_head.headers);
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

        let is_head = req.method == http::Method::HEAD;
        let is_no_body_status = resp_head.status.is_informational()
            || resp_head.status == StatusCode::NO_CONTENT
            || resp_head.status == StatusCode::NOT_MODIFIED;

        let (body_len, decoded_chunk_bytes) = if is_head || is_no_body_status {
            (0, None)
        } else {
            match resp_framing {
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
            }
        };

        Ok((
            resp_head,
            body_len,
            decoded_chunk_bytes,
            upstream_wants_close,
        ))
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
    let (mut resp_head, body_len, decoded_chunk_bytes, upstream_wants_close) = match exchange_res {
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

    let is_head = req.method == http::Method::HEAD;
    let is_no_body_status = resp_head.status.is_informational()
        || resp_head.status == http::StatusCode::NO_CONTENT
        || resp_head.status == http::StatusCode::NOT_MODIFIED;

    let can_reuse_upstream = !upstream_wants_close
        && if is_head || is_no_body_status || decoded_chunk_bytes.is_some() {
            conn.upstream_read_buf.is_empty()
        } else {
            conn.upstream_read_buf.len() == body_len
        };
    if can_reuse_upstream {
        drop(lease_guard.commit());
    } else {
        drop(lease_guard);
    }

    if req.version == http::Version::HTTP_10 {
        resp_head.version = http::Version::HTTP_10;
    }

    let transformed_body: Option<bytes::Bytes> = if let Some(post_hooks) = &plan.post_response_hooks
    {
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
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req.uri,
            &req.headers,
            &mut l7_resp,
        )
        .await;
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

    conn.write_buf.clear();
    conn.encode_head(
        resp_head.version,
        resp_head.status,
        &resp_head.headers,
        if is_no_body {
            None
        } else {
            Some(actual_body_len)
        },
        force_close,
    );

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

pub(crate) async fn serve_h2<IO>(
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

    let body = match conn
        .read_body_into_slab(framing, Some((&meta.memory_arena, meta.io_owner)))
        .await
    {
        Ok(b) => b,
        Err(Http1Outcome::Timeout) => {
            let err_resp = Http1ServerResponse::from_static(
                StatusCode::REQUEST_TIMEOUT,
                b"408 Request Timeout: client body read idle timeout exceeded\n",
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

    let is_tls = upstream.is_tls();
    let upstream_host = upstream.target_host();
    let max_body_size = h2_config.max_body_size.min(conn.config().max_body_size);
    let mut pipe_res = send_h2_buffered(
        &client,
        &mut req_head,
        &body_bytes,
        is_tls,
        upstream_host,
        max_body_size,
    )
    .await;
    if let Err(ref e) = pipe_res
        && e.is_refused_or_goaway()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/2 stream refused or connection closed; self-healing with fresh connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&h2_config).await {
            conn.last_upstream_ip = fresh_lease.endpoint.0;
            conn.last_upstream_port_be = fresh_lease.endpoint.1;
            pipe_res = send_h2_buffered(
                &fresh_client,
                &mut req_head,
                &body_bytes,
                is_tls,
                upstream_host,
                max_body_size,
            )
            .await;
        }
    }

    match pipe_res {
        Ok(mut resp) => {
            if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
                resp.headers
                    .insert(crate::pipeline::X_REQUEST_ID, req_id.clone());
            }
            if let Some(post_hooks) = &plan.post_response_hooks {
                let initial_body = if plan.is_response_payload_passthrough() {
                    velda_core::Body::Empty
                } else {
                    std::mem::take(&mut resp.body)
                };
                let mut l7_resp = velda_core::L7Response::new(
                    resp.status,
                    resp.version,
                    std::mem::take(&mut resp.headers),
                    initial_body,
                );
                velda_plugin::run_post_response_plan(
                    &plan.arena,
                    post_hooks,
                    req_state,
                    &req_head.uri,
                    &req_head.headers,
                    &mut l7_resp,
                )
                .await;
                resp.status = l7_resp.status;
                resp.headers = l7_resp.headers;
                if !matches!(l7_resp.body, velda_core::Body::Empty) {
                    resp.body = l7_resp.body;
                }
            }
            meta.inject_response_headers(&mut resp.headers);
            conn.send_response(&resp).await?;
            Ok(())
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/2 upstream pipe failed"
            );
            let mut err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            Err(Http1Outcome::ConnectionClosed)
        }
    }
}

async fn send_h2_buffered(
    client: &velda_http2::client::connection::Http2Client,
    req_head: &mut Http1ServerRequestHead,
    body: &bytes::Bytes,
    is_tls: bool,
    upstream_host: &str,
    max_body_size: usize,
) -> Result<Http1ServerResponse, velda_http2::outcome::Http2Outcome> {
    let scheme = if is_tls { "https" } else { "http" };
    let authority = req_head
        .headers
        .get(http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| req_head.uri.host())
        .unwrap_or(upstream_host);
    let path_and_query = req_head
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/");
    let mut uri = http::Uri::builder()
        .scheme(scheme)
        .authority(authority)
        .path_and_query(path_and_query)
        .build()
        .unwrap_or_else(|_| req_head.uri.clone());

    let body_opt = (!body.is_empty()).then(|| body.clone());
    let mut response = client
        .send_buffered_reusable(req_head.method, &mut uri, &mut req_head.headers, body_opt)
        .await?;

    let expected_len = response
        .headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| velda_http1::wire::parse_ascii_digits(v.as_bytes()).ok())
        .unwrap_or(0);
    if expected_len > max_body_size {
        return Ok(Http1ServerResponse::from_static(
            StatusCode::PAYLOAD_TOO_LARGE,
            b"413 Payload Too Large\n",
        ));
    }
    let resp_body = if let Some(inline) = response.body.take_inline_eof() {
        if inline.len() > max_body_size {
            return Ok(Http1ServerResponse::from_static(
                StatusCode::PAYLOAD_TOO_LARGE,
                b"413 Payload Too Large\n",
            ));
        }
        velda_core::Body::Bytes(inline)
    } else if response.body.is_end_stream() {
        velda_core::Body::Empty
    } else {
        let mut resp_buf = BytesMut::with_capacity(expected_len.min(max_body_size));
        while let Some(chunk) = response.body.recv_chunk().await? {
            if resp_buf.len() + chunk.len() > max_body_size {
                return Ok(Http1ServerResponse::from_static(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    b"413 Payload Too Large\n",
                ));
            }
            resp_buf.extend_from_slice(&chunk);
        }
        velda_core::Body::Bytes(resp_buf.freeze())
    };

    Ok(Http1ServerResponse::new(
        response.status,
        http::Version::HTTP_11,
        response.headers,
        resp_body,
    ))
}

pub(crate) async fn serve_h3<IO>(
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

    let body = match conn
        .read_body_into_slab(framing, Some((&meta.memory_arena, meta.io_owner)))
        .await
    {
        Ok(b) => b,
        Err(Http1Outcome::Timeout) => {
            let err_resp = Http1ServerResponse::from_static(
                StatusCode::REQUEST_TIMEOUT,
                b"408 Request Timeout: client body read idle timeout exceeded\n",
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

    sanitize_h3_headers(&mut req_head.headers);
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

    let (client, lease) = match upstream.acquire(&h3_config).await {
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

    let mut pipe_res = client.send_request(&l7_req).await;
    let mut _fresh_lease_guard = None;
    if pipe_res
        .as_ref()
        .err()
        .is_some_and(|e| e.is_connection_closed())
    {
        lease.mark_goaway();
        drop(lease);
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&h3_config).await {
            let (__u_ip, __u_port) = fresh_client.target();
            conn.last_upstream_ip = __u_ip;
            conn.last_upstream_port_be = __u_port;
            pipe_res = fresh_client.send_request(&l7_req).await;
            _fresh_lease_guard = Some(fresh_lease);
        }
    } else {
        drop(lease);
    }

    match pipe_res {
        Ok(mut l7_resp) => {
            if let Some(ref req_id) = req_id {
                l7_resp
                    .headers
                    .insert(crate::pipeline::X_REQUEST_ID, req_id.clone());
            }
            if let Some(post_hooks) = &plan.post_response_hooks {
                velda_plugin::run_post_response_plan(
                    &plan.arena,
                    post_hooks,
                    req_state,
                    &l7_req.uri,
                    &l7_req.headers,
                    &mut l7_resp,
                )
                .await;
            }
            meta.inject_response_headers(&mut l7_resp.headers);
            let server_resp = Http1ServerResponse::new(
                l7_resp.status,
                http::Version::HTTP_11,
                l7_resp.headers,
                l7_resp.body,
            );
            conn.send_response(&server_resp).await?;
            if conn.read_buf.is_empty() {
                conn.compact_buffers();
            }
            Ok(())
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream buffered pipe failed"
            );
            let mut err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            )
            .with_header(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            meta.inject_response_headers(&mut err_resp.headers);
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            Err(Http1Outcome::ConnectionClosed)
        }
    }
}
