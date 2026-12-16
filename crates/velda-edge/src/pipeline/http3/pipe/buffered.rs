use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use bytes::Buf;
use bytes::BytesMut;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use velda_core::Body;
use velda_core::L7Request;
use velda_core::L7Response;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::response::is_connection_close;
use velda_http3::client::connector::Http3Client;
use velda_http3::config::Http3Config;
use velda_http3::outcome::Http3Outcome;

pub(crate) async fn serve_h1(
    req: &mut L7Request,
    upstream: &Arc<Http1Upstream>,
) -> (L7Response, Option<(u128, u16)>, velda_core::Reason) {
    if (!velda_http3::headers::h3_has_bit(
        req.headers.proto_mask(),
        velda_http3::headers::H3_BIT_HOST,
    ) || !req
        .headers
        .contains_prehashed(&velda_http3::headers::H3_KEY_HOST))
        && let Some(hv) = velda_http3::server::header::extract_host(&req.headers, &req.uri)
            .and_then(|host| HeaderValue::from_str(host).ok())
    {
        req.headers
            .insert_prehashed(&velda_http3::headers::H3_KEY_HOST, hv);
    }
    let headers = &req.headers;

    let mut lease = match upstream.acquire().await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection for H3->H1 bridge"
            );
            return (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(lease.endpoint);

    let (head, framing) = {
        let (stream, read_buf, write_buf) = lease.split_all();
        write_buf.clear();

        let attempt = async {
            velda_http1::client::request::send_request_parts(
                &req.method,
                &req.uri,
                headers,
                &req.body,
                stream,
                write_buf,
            )
            .await?;
            velda_http1::client::response::read_response_head(stream, read_buf, &upstream.config)
                .await
        };

        match attempt.await {
            Ok(parts) => parts,
            Err(e) if lease.is_reused && e.is_stale_connection() => {
                lease.mark_closed();
                tracing::debug!(
                    upstream = %upstream.id(),
                    "Stale pooled HTTP/1.1 connection detected in H3->H1 bridge; retrying with fresh connection"
                );
                match upstream.acquire_fresh().await {
                    Ok(mut fresh_lease) => {
                        upstream_addr = Some(fresh_lease.endpoint);
                        let (f_stream, f_read_buf, f_write_buf) = fresh_lease.split_all();
                        f_write_buf.clear();
                        let retry_res = async {
                            velda_http1::client::request::send_request_parts(
                                &req.method,
                                &req.uri,
                                headers,
                                &req.body,
                                f_stream,
                                f_write_buf,
                            )
                            .await?;
                            velda_http1::client::response::read_response_head(
                                f_stream,
                                f_read_buf,
                                &upstream.config,
                            )
                            .await
                        }
                        .await;

                        match retry_res {
                            Ok(parts) => {
                                lease = fresh_lease;
                                parts
                            }
                            Err(retry_err) => {
                                fresh_lease.mark_closed();
                                tracing::warn!(
                                    error = %retry_err,
                                    upstream = %upstream.id(),
                                    "HTTP/1.1 upstream buffered bridge pipe failed after retry"
                                );
                                return (
                                    L7Response::from_bytes(
                                        StatusCode::BAD_GATEWAY,
                                        format!("502 Bad Gateway: {retry_err}\n").into_bytes(),
                                    )
                                    .with_header(
                                        CONTENT_TYPE,
                                        HeaderValue::from_static("text/plain; charset=utf-8"),
                                    ),
                                    upstream_addr,
                                    velda_core::Reason::UpstreamError,
                                );
                            }
                        }
                    }
                    Err(fresh_err) => {
                        tracing::warn!(
                            error = %fresh_err,
                            upstream = %upstream.id(),
                            "Failed to acquire fresh connection for self-healing retry"
                        );
                        return (
                            L7Response::from_bytes(
                                StatusCode::BAD_GATEWAY,
                                format!("502 Bad Gateway: {fresh_err}\n").into_bytes(),
                            )
                            .with_header(
                                CONTENT_TYPE,
                                HeaderValue::from_static("text/plain; charset=utf-8"),
                            ),
                            upstream_addr,
                            velda_core::Reason::UpstreamError,
                        );
                    }
                }
            }
            Err(e) => {
                lease.mark_closed();
                tracing::warn!(
                    error = %e,
                    upstream = %upstream.id(),
                    "HTTP/1.1 upstream buffered bridge pipe failed"
                );
                return (
                    L7Response::from_bytes(
                        StatusCode::BAD_GATEWAY,
                        format!("502 Bad Gateway: {e}\n").into_bytes(),
                    )
                    .with_header(
                        CONTENT_TYPE,
                        HeaderValue::from_static("text/plain; charset=utf-8"),
                    ),
                    upstream_addr,
                    velda_core::Reason::UpstreamError,
                );
            }
        }
    };

    if is_connection_close(&head.headers) {
        lease.mark_closed();
    }

    let is_no_body = req.method == http::Method::HEAD
        || head.status.is_informational()
        || head.status == StatusCode::NO_CONTENT
        || head.status == StatusCode::NOT_MODIFIED;

    let (stream, read_buf) = lease.split_read();
    let body = if is_no_body {
        velda_core::Body::Empty
    } else {
        match framing {
            Http1BodyFraming::Empty => velda_core::Body::Empty,
            Http1BodyFraming::ContentLength(body_len) => {
                if body_len > upstream.config.max_body_size {
                    lease.mark_closed();
                    return (
                        L7Response::from_static(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            b"413 Payload Too Large\n",
                        ),
                        upstream_addr,
                        velda_core::Reason::UpstreamError,
                    );
                }
                if body_len > 0 {
                    if read_buf.len() < body_len {
                        let needed = body_len - read_buf.len();
                        read_buf.reserve(needed);
                        while read_buf.len() < body_len {
                            match stream.read_buf(read_buf).await {
                                Ok(0) => {
                                    lease.mark_closed();
                                    return (
                                        L7Response::from_static(
                                            StatusCode::BAD_GATEWAY,
                                            b"502 Bad Gateway: Premature connection EOF while reading body\n",
                                        ),
                                        upstream_addr,
                                        velda_core::Reason::UpstreamError,
                                    );
                                }
                                Ok(_) => {}
                                Err(e) => {
                                    lease.mark_closed();
                                    return (
                                        L7Response::from_bytes(
                                            StatusCode::BAD_GATEWAY,
                                            format!("502 Bad Gateway: {e}\n").into_bytes(),
                                        ),
                                        upstream_addr,
                                        velda_core::Reason::UpstreamError,
                                    );
                                }
                            }
                        }
                    }
                    let body_bytes = if body_len <= 4096 && read_buf.capacity() >= 16384 {
                        let b = bytes::Bytes::copy_from_slice(&read_buf[..body_len]);
                        read_buf.advance(body_len);
                        b
                    } else {
                        read_buf.split_to(body_len).freeze()
                    };
                    velda_core::Body::Bytes(body_bytes)
                } else {
                    velda_core::Body::Empty
                }
            }
            Http1BodyFraming::Chunked => {
                let mut chunked_body = BytesMut::with_capacity(4096);
                loop {
                    match velda_http1::client::response::read_next_chunk(stream, read_buf).await {
                        Ok(Some(chunk)) => {
                            if chunked_body.len() + chunk.len() > upstream.config.max_body_size {
                                lease.mark_closed();
                                return (
                                    L7Response::from_static(
                                        StatusCode::PAYLOAD_TOO_LARGE,
                                        b"413 Payload Too Large\n",
                                    ),
                                    upstream_addr,
                                    velda_core::Reason::UpstreamError,
                                );
                            }
                            chunked_body.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(e) => {
                            lease.mark_closed();
                            return (
                                L7Response::from_bytes(
                                    StatusCode::BAD_GATEWAY,
                                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                                ),
                                upstream_addr,
                                velda_core::Reason::UpstreamError,
                            );
                        }
                    }
                }
                if chunked_body.is_empty() {
                    velda_core::Body::Empty
                } else {
                    velda_core::Body::Bytes(chunked_body.freeze())
                }
            }
        }
    };

    read_buf.clear();
    drop(lease);

    (
        L7Response::new(head.status, head.version, head.headers, body),
        upstream_addr,
        velda_core::Reason::Ok,
    )
}

pub(crate) async fn serve_h2(
    req: &mut L7Request,
    upstream: &Arc<Http2Upstream>,
) -> (L7Response, Option<(u128, u16)>, velda_core::Reason) {
    let body_bytes = req.body.to_bytes();

    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 connection for H3->H2 bridge"
            );
            return (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(lease.endpoint);

    let mut pipe_res = send_h2_buffered(&client, req, &body_bytes).await;
    let mut _fresh_lease_guard = None;
    if let Err(ref e) = pipe_res
        && e.is_refused_or_goaway()
    {
        lease.mark_goaway();
        drop(lease);
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/2 stream refused or connection closed; self-healing with fresh connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_lease.endpoint);
            pipe_res = send_h2_buffered(&fresh_client, req, &body_bytes).await;
            if pipe_res.is_err() {
                fresh_lease.mark_goaway();
            }
            _fresh_lease_guard = Some(fresh_lease);
        }
    }

    match pipe_res {
        Ok(resp) => (resp, upstream_addr, velda_core::Reason::Ok),
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/2 upstream buffered pipe failed"
            );
            (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                upstream_addr,
                velda_core::Reason::UpstreamError,
            )
        }
    }
}

async fn send_h2_buffered(
    client: &velda_http2::client::connection::Http2Client,
    req: &mut L7Request,
    body: &bytes::Bytes,
) -> Result<L7Response, velda_http2::outcome::Http2Outcome> {
    let body_opt = (!body.is_empty()).then(|| body.clone());
    let mut response = client
        .send_buffered_reusable(req.method, &mut req.uri, &mut req.headers, body_opt)
        .await?;

    let resp_body = if let Some(inline) = response.body.take_inline_eof() {
        velda_core::Body::Bytes(inline)
    } else if response.body.is_end_stream() {
        velda_core::Body::Empty
    } else {
        let content_len = response
            .headers
            .get(http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4096);
        let mut resp_buf = BytesMut::with_capacity(content_len.min(65536));
        while let Some(chunk) = response.body.recv_chunk().await? {
            resp_buf.extend_from_slice(&chunk);
        }
        velda_core::Body::Bytes(resp_buf.freeze())
    };

    Ok(L7Response::new(
        response.status,
        http::Version::HTTP_3,
        response.headers,
        resp_body,
    ))
}

async fn forward_buffered(
    client: &Http3Client,
    req: &L7Request,
    config: &Http3Config,
) -> Result<L7Response, Http3Outcome> {
    let b = req.body.as_slice();
    if b.len() > config.max_body_size {
        return Err(Http3Outcome::PayloadTooLarge(b.len()));
    }

    let is_head = req.method == velda_core::HttpMethod::Head;
    let resp = client.send_request(req).await?;

    if velda_http3::headers::h3_has_bit(
        resp.headers.proto_mask(),
        velda_http3::headers::H3_BIT_CONTENT_TYPE,
    ) && let Some(content_type) = resp
        .headers
        .get_prehashed(&velda_http3::headers::H3_KEY_CONTENT_TYPE)
        && content_type
            .as_bytes()
            .windows(b"text/event-stream".len())
            .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
    {
        return Err(Http3Outcome::StreamingViolation(
            "Upstream returned text/event-stream (SSE), but server streaming is disabled on this listener".into(),
        ));
    }

    let b = resp.body.as_slice();
    if b.len() > config.max_body_size {
        return Err(Http3Outcome::PayloadTooLarge(b.len()));
    }

    let is_no_body = resp.status.is_informational()
        || resp.status == StatusCode::NO_CONTENT
        || resp.status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body {
        return Ok(L7Response::new(
            resp.status,
            resp.version,
            resp.headers,
            Body::Empty,
        ));
    }

    Ok(resp)
}

pub(crate) async fn serve_h3(
    req: &L7Request,
    upstream: &Arc<Http3Upstream>,
) -> (L7Response, Option<(u128, u16)>, velda_core::Reason) {
    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 connection"
            );
            return (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                None,
                velda_core::Reason::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(client.target());

    let mut pipe_res = forward_buffered(&client, req, &upstream.config).await;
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
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_client.target());
            pipe_res = forward_buffered(&fresh_client, req, &upstream.config).await;
            _fresh_lease_guard = Some(fresh_lease);
        }
    } else {
        drop(lease);
    }

    match pipe_res {
        Ok(resp) => (resp, upstream_addr, velda_core::Reason::Ok),
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream buffered request failed"
            );
            (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                upstream_addr,
                velda_core::Reason::UpstreamError,
            )
        }
    }
}
