use crate::pipeline::DownstreamMeta;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use bytes::Buf;
use bytes::Bytes;
use bytes::BytesMut;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use velda_core::Body;
use velda_http1::client::header::sanitize_headers;
use velda_http1::client::request::send_request_parts;
use velda_http1::client::response::read_response_head;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::request::Http1ServerRequestHead;
use velda_http1::server::response::Http1ServerResponse;
use velda_http1::wire::ProgressiveChunkDecoder;
use velda_http1::wire::encode_chunk;
use velda_http1::wire::send_chunk;
use velda_http1::wire::send_chunked_end;
use velda_http2::config::Http2Config;
use velda_http3::config::Http3Config;
use velda_http3::headers::sanitize_headers as sanitize_h3_headers;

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
    if req_head.is_expect_100_continue() && framing != Http1BodyFraming::Empty {
        if let Err(e) = conn.send_100_continue().await {
            tracing::debug!(error = %e, "Failed to send 100 Continue downstream");
            return Err(e);
        }
        req_head.headers.remove(http::header::EXPECT);
    }

    let mut upstream_lease = match upstream.acquire().await {
        Ok(lease) => lease,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/1.1 connection"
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
    conn.last_upstream_ip = upstream_lease.endpoint.0;
    conn.last_upstream_port_be = upstream_lease.endpoint.1;

    let cfg = *conn.config();
    sanitize_headers(&mut req_head.headers);
    let req_id = req_head
        .headers
        .get(&crate::pipeline::X_REQUEST_ID)
        .cloned();

    if framing == Http1BodyFraming::Empty {
        velda_http1::server::connection::tee_end(&mut conn.body_tee);
        let req = velda_http1::server::request::Http1ServerRequest::new(
            req_head.method,
            req_head.uri,
            req_head.version,
            req_head.headers,
            Body::Empty,
        );

        let res = async {
            send_request_parts(
                &req.method,
                &req.uri,
                &req.headers,
                &req.body,
                &mut *upstream_lease,
                &mut conn.upstream_write_buf,
            )
            .await?;
            let (mut resp_head, resp_framing) = read_response_head(
                &mut *upstream_lease,
                &mut conn.upstream_read_buf,
                &cfg,
            )
            .await?;
            sanitize_headers(&mut resp_head.headers);
            if let Some(ref req_id) = req_id {
                resp_head
                    .headers
                    .insert(crate::pipeline::X_REQUEST_ID, req_id.clone());
            }

            if let Some(post_hooks) = &plan.post_response_hooks {
                let mut l7_resp = velda_core::L7Response::new(
                    resp_head.status,
                    resp_head.version,
                    std::mem::take(&mut resp_head.headers),
                    velda_core::Body::Empty,
                );
                velda_plugin::run_post_response_plugins(
                    post_hooks,
                    req_state,
                    &req.headers,
                    &mut l7_resp,
                );
                resp_head.status = l7_resp.status;
                resp_head.headers = l7_resp.headers;
            }
            meta.inject_response_headers(&mut resp_head.headers);

            let is_head = req.method == http::Method::HEAD;
            let is_no_body_status = resp_head.status.is_informational()
                || resp_head.status == StatusCode::NO_CONTENT
                || resp_head.status == StatusCode::NOT_MODIFIED;

            if is_head || is_no_body_status {
                conn.write_buf.clear();
                conn.encode_head(
                    resp_head.version,
                    resp_head.status,
                    &resp_head.headers,
                    Some(0),
                    conn.close_requested,
                );
                conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
                if resp_head
                    .headers
                    .get(http::header::CONNECTION)
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|s| s.eq_ignore_ascii_case("close"))
                {
                    conn.close_requested = true;
                }
                return Ok::<(), Http1Outcome>(());
            }

            match resp_framing {
                Http1BodyFraming::Empty => {
                    conn.write_buf.clear();
                    conn.encode_head(
                        resp_head.version,
                        resp_head.status,
                        &resp_head.headers,
                        Some(0),
                        conn.close_requested,
                    );
                    conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
                    if resp_head
                        .headers
                        .get(http::header::CONNECTION)
                        .and_then(|h| h.to_str().ok())
                        .is_some_and(|s| s.eq_ignore_ascii_case("close"))
                    {
                        conn.close_requested = true;
                    }
                }
                Http1BodyFraming::ContentLength(len) => {
                    if len > cfg.max_body_size {
                        return Err(Http1Outcome::PayloadTooLarge(len));
                    }
                    if conn.upstream_read_buf.len() < len {
                        let needed = len - conn.upstream_read_buf.len();
                        conn.upstream_read_buf.reserve(needed);
                        while conn.upstream_read_buf.len() < len {
                            let n = upstream_lease
                                .read_buf(&mut conn.upstream_read_buf)
                                .await.map_err(velda_http1::Http1Outcome::Io)?;
                            if n == 0 {
                                return Err(Http1Outcome::Parse(
                                    "Unexpected EOF while reading upstream response body: premature connection close".into(),
                                ));
                            }
                        }
                    }
                    conn.write_buf.clear();
                    conn.encode_head(
                        resp_head.version,
                        resp_head.status,
                        &resp_head.headers,
                        Some(len),
                        conn.close_requested,
                    );
                    if len > 0 {
                        conn.write_buf.extend_from_slice(&conn.upstream_read_buf[..len]);
                        conn.upstream_read_buf.advance(len);
                    }
                    conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
                    conn.last_bytes_tx += len as u64;
                    if resp_head
                        .headers
                        .get(http::header::CONNECTION)
                        .and_then(|h| h.to_str().ok())
                        .is_some_and(|s| s.eq_ignore_ascii_case("close"))
                    {
                        conn.close_requested = true;
                    }
                }
                Http1BodyFraming::Chunked => {
                    return Err(Http1Outcome::StreamingViolation(
                        "Upstream returned chunked transfer-encoding on client-streaming route with server streaming disabled".into(),
                    ));
                }
            }
            Ok::<(), Http1Outcome>(())
        }
        .await;

        if res.is_err() {
            upstream_lease.mark_closed();
        }
        return res;
    }

    let pipe_res = async {
        velda_http1::client::request::encode_request_head_chunked(
            &req_head,
            &mut conn.upstream_write_buf,
        );

        let mut total_body_bytes = 0usize;
        let idle_timeout = Duration::from_millis(cfg.idle_timeout_ms);
        let target_reserve = cfg.client_body_buffer_size.max(65536);
        let mut sent_terminal = false;
        let mut decoder = ProgressiveChunkDecoder::new();

        while let Some(slice) = decoder.decode_step(&mut conn.read_buf)? {
            total_body_bytes += slice.len();
            if total_body_bytes > cfg.max_body_size {
                return Err(Http1Outcome::PayloadTooLarge(total_body_bytes));
            }
            velda_http1::server::connection::tee_chunk(&mut conn.body_tee, slice.clone());
            encode_chunk(&slice, &mut conn.upstream_write_buf);
            if conn.upstream_write_buf.len() >= 65536 {
                break;
            }
        }

        if decoder.is_done() {
            velda_http1::wire::encode_chunked_end(&mut conn.upstream_write_buf);
            velda_http1::server::connection::tee_end(&mut conn.body_tee);
            sent_terminal = true;
        }
        conn.last_bytes_rx += total_body_bytes as u64;

        upstream_lease
            .write_all(&conn.upstream_write_buf)
            .await
            .map_err(Http1Outcome::Io)?;
        conn.upstream_write_buf.clear();

        if !sent_terminal {
            loop {
                while let Some(slice) = decoder.decode_step(&mut conn.read_buf)? {
                    total_body_bytes = total_body_bytes
                        .checked_add(slice.len())
                        .ok_or(Http1Outcome::PayloadTooLarge(usize::MAX))?;
                    if total_body_bytes > cfg.max_body_size {
                        return Err(Http1Outcome::PayloadTooLarge(total_body_bytes));
                    }
                    conn.last_bytes_rx += slice.len() as u64;
                    velda_http1::server::connection::tee_chunk(&mut conn.body_tee, slice.clone());
                    send_chunk(&mut *upstream_lease, &slice).await?;
                }

                if decoder.is_done() {
                    sent_terminal = true;
                    break;
                }

                if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < target_reserve {
                    conn.read_buf.reserve(target_reserve);
                }

                let bytes_read = match tokio::time::timeout(
                    idle_timeout,
                    conn.stream.read_buf(&mut conn.read_buf),
                )
                .await
                {
                    Ok(res) => res.map_err(velda_http1::Http1Outcome::Io)?,
                    Err(_) => return Err(Http1Outcome::Timeout),
                };

                if bytes_read == 0 {
                    if decoder.is_done() {
                        sent_terminal = true;
                        break;
                    } else {
                        return Err(Http1Outcome::Parse(
                            "Unexpected EOF while reading chunked body".into(),
                        ));
                    }
                }
            }

            if sent_terminal {
                velda_http1::server::connection::tee_end(&mut conn.body_tee);
                send_chunked_end(&mut *upstream_lease).await?;
            }
        }

        let (mut resp_head, resp_framing) = read_response_head(
            &mut *upstream_lease,
            &mut conn.upstream_read_buf,
            &cfg,
        )
        .await?;
        sanitize_headers(&mut resp_head.headers);
        if let Some(ref req_id) = req_id {
            resp_head
                .headers
                .insert(crate::pipeline::X_REQUEST_ID, req_id.clone());
        }

        if let Some(post_hooks) = &plan.post_response_hooks {
            let mut l7_resp = velda_core::L7Response::new(
                resp_head.status,
                resp_head.version,
                std::mem::take(&mut resp_head.headers),
                velda_core::Body::Empty,
            );
            velda_plugin::run_post_response_plugins(
                post_hooks,
                req_state,
                &req_head.headers,
                &mut l7_resp,
            );
            resp_head.status = l7_resp.status;
            resp_head.headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut resp_head.headers);

        if resp_framing == Http1BodyFraming::Chunked {
            return Err(Http1Outcome::StreamingViolation(
                "Upstream returned chunked transfer-encoding on client-streaming route with server streaming disabled".into(),
            ));
        }

        let is_head = req_head.method == http::Method::HEAD;
        let is_no_body_status = resp_head.status.is_informational()
            || resp_head.status == StatusCode::NO_CONTENT
            || resp_head.status == StatusCode::NOT_MODIFIED;

        if is_head || is_no_body_status {
            conn.write_buf.clear();
            conn.encode_head(
                resp_head.version,
                resp_head.status,
                &resp_head.headers,
                Some(0),
                conn.close_requested,
            );
            conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
            if resp_head
                .headers
                .get(http::header::CONNECTION)
                .and_then(|h| h.to_str().ok())
                .is_some_and(|s| s.eq_ignore_ascii_case("close"))
            {
                conn.close_requested = true;
            }
            return Ok::<(), Http1Outcome>(());
        }

        match resp_framing {
            Http1BodyFraming::Empty => {
                conn.write_buf.clear();
                conn.encode_head(
                    resp_head.version,
                    resp_head.status,
                    &resp_head.headers,
                    Some(0),
                    conn.close_requested,
                );
                conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
                if resp_head
                    .headers
                    .get(http::header::CONNECTION)
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|s| s.eq_ignore_ascii_case("close"))
                {
                    conn.close_requested = true;
                }
            }
            Http1BodyFraming::ContentLength(len) => {
                if len > cfg.max_body_size {
                    return Err(Http1Outcome::PayloadTooLarge(len));
                }
                if conn.upstream_read_buf.len() < len {
                    let needed = len - conn.upstream_read_buf.len();
                    conn.upstream_read_buf.reserve(needed);
                    while conn.upstream_read_buf.len() < len {
                        let n = upstream_lease
                            .read_buf(&mut conn.upstream_read_buf)
                            .await.map_err(velda_http1::Http1Outcome::Io)?;
                        if n == 0 {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream response body: premature connection close".into(),
                            ));
                        }
                    }
                }
                conn.write_buf.clear();
                conn.encode_head(
                    resp_head.version,
                    resp_head.status,
                    &resp_head.headers,
                    Some(len),
                    conn.close_requested,
                );
                if len > 0 {
                    conn.write_buf.extend_from_slice(&conn.upstream_read_buf[..len]);
                    conn.upstream_read_buf.advance(len);
                }
                conn.stream.write_all(&conn.write_buf).await.map_err(velda_http1::Http1Outcome::Io)?;
                if resp_head
                    .headers
                    .get(http::header::CONNECTION)
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|s| s.eq_ignore_ascii_case("close"))
                {
                    conn.close_requested = true;
                }
            }
            Http1BodyFraming::Chunked => unreachable!(),
        }
        Ok::<(), Http1Outcome>(())
    }
    .await;

    if pipe_res.is_err() {
        upstream_lease.mark_closed();
    }

    pipe_res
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

    let (response_future, mut send_stream) = match client
        .send_request(
            req_head.method.clone(),
            uri,
            req_head.headers.clone(),
            false,
        )
        .await
    {
        Ok(parts) => parts,
        Err(e) => {
            tracing::warn!(error = %e, "Failed to initiate HTTP/2 stream for upload");
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::ConnectionClosed);
        }
    };

    match framing {
        Http1BodyFraming::Chunked => {
            let mut decoder = ProgressiveChunkDecoder::new();
            const TARGET_RESERVE: usize = 65536;
            loop {
                while let Some(chunk) = decoder.decode_step(&mut conn.read_buf)? {
                    conn.last_bytes_rx += chunk.len() as u64;
                    velda_http1::server::connection::tee_chunk(&mut conn.body_tee, chunk.clone());
                    send_stream
                        .send_chunk(chunk, false)
                        .await
                        .map_err(|_| Http1Outcome::ConnectionClosed)?;
                }

                if decoder.is_done() {
                    break;
                }

                use tokio::io::AsyncReadExt;
                if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < TARGET_RESERVE {
                    conn.read_buf.reserve(TARGET_RESERVE);
                }
                let n = conn
                    .stream
                    .read_buf(&mut conn.read_buf)
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                if n == 0 {
                    if decoder.is_done() {
                        break;
                    } else {
                        return Err(Http1Outcome::Parse(
                            "Unexpected EOF while reading chunked body".into(),
                        ));
                    }
                }
            }
        }
        Http1BodyFraming::ContentLength(len) => {
            let mut remaining = len;
            while remaining > 0 {
                let available = conn.read_buf.len();
                if available > 0 {
                    let chunk_len = available.min(remaining);
                    let chunk = conn.read_buf.split_to(chunk_len).freeze();
                    remaining = remaining.saturating_sub(chunk_len);
                    conn.last_bytes_rx += chunk_len as u64;
                    velda_http1::server::connection::tee_chunk(&mut conn.body_tee, chunk.clone());
                    send_stream
                        .send_chunk(chunk, false)
                        .await
                        .map_err(|_| Http1Outcome::ConnectionClosed)?;
                    continue;
                }
                let to_read = remaining.min(65536);
                if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < to_read {
                    conn.read_buf.reserve(to_read);
                }
                use tokio::io::AsyncReadExt;
                let n = conn
                    .stream
                    .read_buf(&mut conn.read_buf)
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                if n == 0 {
                    break;
                }
                let chunk_len = n.min(remaining);
                let chunk = conn.read_buf.split_to(chunk_len).freeze();
                remaining = remaining.saturating_sub(chunk_len);
                conn.last_bytes_rx += chunk_len as u64;
                velda_http1::server::connection::tee_chunk(&mut conn.body_tee, chunk.clone());
                send_stream
                    .send_chunk(chunk, false)
                    .await
                    .map_err(|_| Http1Outcome::ConnectionClosed)?;
            }
        }
        Http1BodyFraming::Empty => {}
    }

    velda_http1::server::connection::tee_end(&mut conn.body_tee);
    let _ = send_stream.send_data(Bytes::new(), true);

    let mut response = response_future
        .await
        .map_err(|_| Http1Outcome::ConnectionClosed)?;

    let max_body_size = conn.config().max_body_size;
    let expected_len = response
        .headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| velda_http1::wire::parse_ascii_digits(v.as_bytes()).ok())
        .unwrap_or(0);
    if expected_len > max_body_size {
        let err_resp = Http1ServerResponse::from_bytes(
            StatusCode::PAYLOAD_TOO_LARGE,
            b"413 Payload Too Large\n".to_vec(),
        );
        conn.close_requested = true;
        conn.send_response(&err_resp).await?;
        return Ok(());
    }
    let mut resp_body = BytesMut::with_capacity(expected_len.min(max_body_size));
    while let Some(chunk) = response
        .body
        .recv_chunk()
        .await
        .map_err(|_| Http1Outcome::ConnectionClosed)?
    {
        if resp_body.len() + chunk.len() > max_body_size {
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::PAYLOAD_TOO_LARGE,
                b"413 Payload Too Large\n".to_vec(),
            );
            conn.close_requested = true;
            conn.send_response(&err_resp).await?;
            return Ok(());
        }
        resp_body.extend_from_slice(&chunk);
    }

    let mut status = response.status;
    let frozen_body = resp_body.freeze();
    let initial_body = if plan.is_response_payload_passthrough() {
        velda_core::Body::Empty
    } else {
        velda_core::Body::Bytes(frozen_body.clone())
    };
    let mut final_body = velda_core::Body::Bytes(frozen_body);

    let mut h1_headers = response.headers;
    if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
        h1_headers.insert_bypass(crate::pipeline::X_REQUEST_ID, req_id.clone());
    }
    if let Some(post_hooks) = &plan.post_response_hooks {
        let mut l7_resp =
            velda_core::L7Response::new(status, http::Version::HTTP_11, h1_headers, initial_body);
        velda_plugin::run_post_response_plugins(
            post_hooks,
            req_state,
            &req_head.headers,
            &mut l7_resp,
        );
        status = l7_resp.status;
        h1_headers = l7_resp.headers;
        if !matches!(l7_resp.body, velda_core::Body::Empty) {
            final_body = l7_resp.body;
        }
    }
    meta.inject_response_headers(&mut h1_headers);
    let server_resp =
        Http1ServerResponse::new(status, http::Version::HTTP_11, h1_headers, final_body);
    conn.send_response(&server_resp).await?;

    Ok(())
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

    sanitize_h3_headers(&mut req_head.headers);

    let h3_config = Http3Config::auto();

    let (client, lease) = match upstream.acquire(&h3_config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 client for client stream"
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
                let mut acc = BytesMut::new();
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
                "HTTP/3 connection closed; self-healing with fresh QUIC connection for client stream"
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
                        "Failed to open HTTP/3 stream on fresh connection"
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
                "Failed to open HTTP/3 progressive request stream"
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

    if let Some(ref chunk) = initial_chunk {
        velda_http1::server::connection::tee_chunk(&mut conn.body_tee, chunk.clone());
    }
    if initial_is_fin {
        velda_http1::server::connection::tee_end(&mut conn.body_tee);
    }
    if !initial_is_fin {
        match framing {
            Http1BodyFraming::Empty => {
                velda_http1::server::connection::tee_end(&mut conn.body_tee);
                let _ = sender.finish().await;
            }
            Http1BodyFraming::Chunked => {
                let mut decoder = chunked_decoder.unwrap_or_default();
                const TARGET_RESERVE: usize = 65536;
                loop {
                    while let Some(chunk) = decoder.decode_step(&mut conn.read_buf)? {
                        conn.last_bytes_rx += chunk.len() as u64;
                        velda_http1::server::connection::tee_chunk(
                            &mut conn.body_tee,
                            chunk.clone(),
                        );
                        sender
                            .send_chunk(chunk)
                            .await
                            .map_err(|_| Http1Outcome::ConnectionClosed)?;
                    }

                    if decoder.is_done() {
                        break;
                    }

                    if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < TARGET_RESERVE
                    {
                        conn.read_buf.reserve(TARGET_RESERVE);
                    }
                    let n = conn
                        .stream
                        .read_buf(&mut conn.read_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                    if n == 0 {
                        if decoder.is_done() {
                            break;
                        } else {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading chunked body".into(),
                            ));
                        }
                    }
                }
                velda_http1::server::connection::tee_end(&mut conn.body_tee);
                let _ = sender.finish().await;
            }
            Http1BodyFraming::ContentLength(total_len) => {
                let initial_len = initial_chunk.as_ref().map(|c| c.len()).unwrap_or(0);
                let mut remaining = total_len.saturating_sub(initial_len);
                const COALESCE_TARGET: usize = 65536;
                while remaining > 0 {
                    let available = conn.read_buf.len();
                    if available > 0 {
                        let chunk_len = available.min(remaining);
                        let chunk = conn.read_buf.split_to(chunk_len).freeze();
                        remaining = remaining.saturating_sub(chunk_len);
                        conn.last_bytes_rx += chunk_len as u64;
                        let is_fin = remaining == 0;
                        velda_http1::server::connection::tee_chunk(
                            &mut conn.body_tee,
                            chunk.clone(),
                        );
                        sender
                            .send_chunk_fin(chunk, is_fin)
                            .await
                            .map_err(|_| Http1Outcome::ConnectionClosed)?;
                        continue;
                    }

                    let to_read = remaining.min(COALESCE_TARGET);
                    if conn.read_buf.capacity().saturating_sub(conn.read_buf.len()) < to_read {
                        conn.read_buf.reserve(to_read);
                    }
                    let n = conn
                        .stream
                        .read_buf(&mut conn.read_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                    if n == 0 {
                        break;
                    }
                }
                if remaining == 0 {
                    velda_http1::server::connection::tee_end(&mut conn.body_tee);
                }
                if remaining > 0 {
                    let _ = sender.finish().await;
                }
            }
        }
    }

    let mut resp_stream = response_rx
        .await
        .map_err(|_| Http1Outcome::ConnectionClosed)?
        .map_err(|_| Http1Outcome::ConnectionClosed)?;
    let should_close = conn.close_requested;
    let mut resp_headers = std::mem::take(&mut resp_stream.headers);
    if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
        resp_headers.insert_bypass(crate::pipeline::X_REQUEST_ID, req_id.clone());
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

    let is_no_body_status = resp_status.is_informational()
        || resp_status == StatusCode::NO_CONTENT
        || resp_status == StatusCode::NOT_MODIFIED;

    if is_no_body_status {
        conn.write_buf.clear();
        conn.encode_head(
            http::Version::HTTP_11,
            resp_status,
            &resp_headers,
            Some(0),
            should_close,
        );
        conn.stream
            .write_all(&conn.write_buf)
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        conn.stream
            .flush()
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        return Ok(());
    }

    let cl_opt = resp_headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());

    if let Some(content_len) = cl_opt
        && content_len <= 65536
    {
        let mut body_buf = BytesMut::with_capacity(content_len);
        while body_buf.len() < content_len {
            match resp_stream.next_chunk().await {
                Some(Ok(chunk)) => body_buf.extend_from_slice(&chunk[..]),
                Some(Err(e)) => {
                    tracing::warn!(error = %e, "Error reading response chunk from HTTP/3 upstream");
                    return Err(Http1Outcome::ConnectionClosed);
                }
                None => break,
            }
        }
        conn.write_buf.clear();
        conn.encode_head(
            http::Version::HTTP_11,
            resp_status,
            &resp_headers,
            Some(body_buf.len()),
            should_close,
        );
        conn.write_buf.extend_from_slice(&body_buf);
        conn.stream
            .write_all(&conn.write_buf)
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        conn.last_bytes_tx += body_buf.len() as u64;
        return Ok(());
    }

    conn.write_buf.clear();
    conn.encode_chunked_head(
        http::Version::HTTP_11,
        resp_status,
        &resp_headers,
        should_close,
    );
    conn.stream
        .write_all(&conn.write_buf)
        .await
        .map_err(velda_http1::Http1Outcome::Io)?;

    while let Some(chunk_res) = resp_stream.next_chunk().await {
        match chunk_res {
            Ok(chunk) => {
                send_chunk(&mut conn.stream, &chunk[..]).await?;
                conn.last_bytes_tx += chunk.len() as u64;
            }
            Err(e) => {
                tracing::warn!(error = %e, "Error reading response chunk from HTTP/3 upstream");
                return Err(Http1Outcome::ConnectionClosed);
            }
        }
    }

    send_chunked_end(&mut conn.stream).await?;
    conn.stream
        .flush()
        .await
        .map_err(velda_http1::Http1Outcome::Io)?;
    Ok(())
}
