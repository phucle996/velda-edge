use crate::pipeline::DownstreamMeta;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use crate::upstream::LeaseGuard;
use bytes::Buf;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use http::header::HeaderValue;
use std::sync::Arc;
use tokio::io::AsyncRead;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use velda_core::Body;
use velda_core::L7Request;
use velda_http1::client::header::sanitize_headers;
use velda_http1::client::request::send_request_parts;
use velda_http1::client::response::read_chunk_sized;
use velda_http1::client::response::read_next_chunk;
use velda_http1::client::response::read_response_head;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::request::Http1ServerRequest;
use velda_http1::server::request::Http1ServerRequestHead;
use velda_http1::server::response::HeadEncodeOptions;
use velda_http1::server::response::Http1ServerResponse;
use velda_http1::server::response::Http1ServerResponseHead;
use velda_http1::server::response::is_connection_close;
use velda_http1::wire::send_chunk;
use velda_http1::wire::send_chunked_end;
use velda_http1::wire::send_coalesced_chunks;
use velda_http2::config::Http2Config;
use velda_http3::config::Http3Config;
use velda_http3::headers::sanitize_headers as sanitize_h3_headers;
use velda_http3::outcome::Http3Outcome;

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

    let upstream_lease = match upstream.acquire().await {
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
    let mut lease_guard = LeaseGuard::new(upstream_lease);

    let cfg = *conn.config();
    let mut req = Http1ServerRequest {
        method: req_head.method,
        uri: req_head.uri,
        version: req_head.version,
        headers: req_head.headers,
        body,
    };
    sanitize_headers(&mut req.headers);

    let (mut resp_head, resp_framing) = {
        conn.upstream_read_buf.clear();
        if conn.upstream_read_buf.capacity() < 4096 {
            conn.upstream_read_buf.reserve(65536);
        }

        let exchange_attempt = async {
            send_request_parts(
                &req.method,
                &req.uri,
                &req.headers,
                &req.body,
                &mut *lease_guard,
                &mut conn.upstream_write_buf,
            )
            .await?;
            read_response_head(&mut *lease_guard, &mut conn.upstream_read_buf, &cfg).await
        };

        match exchange_attempt.await {
            Ok(head_and_framing) => head_and_framing,
            Err(e) if lease_guard.is_reused() && e.is_stale_connection() => {
                tracing::debug!(
                    upstream = %upstream.id(),
                    "Stale pooled HTTP/1.1 connection detected; self-healing with fresh connection"
                );

                match upstream.acquire_fresh().await {
                    Ok(mut fresh_lease) => {
                        conn.last_upstream_ip = fresh_lease.endpoint.0;
                        conn.last_upstream_port_be = fresh_lease.endpoint.1;
                        conn.upstream_read_buf.clear();
                        let retry_res = async {
                            send_request_parts(
                                &req.method,
                                &req.uri,
                                &req.headers,
                                &req.body,
                                &mut *fresh_lease,
                                &mut conn.upstream_write_buf,
                            )
                            .await?;
                            read_response_head(&mut *fresh_lease, &mut conn.upstream_read_buf, &cfg)
                                .await
                        }
                        .await;

                        match retry_res {
                            Ok(head_and_framing) => {
                                lease_guard.replace(fresh_lease);
                                head_and_framing
                            }
                            Err(retry_err) => {
                                fresh_lease.mark_closed();
                                return Err(retry_err);
                            }
                        }
                    }
                    Err(fresh_err) => {
                        tracing::warn!(
                            error = %fresh_err,
                            upstream = %upstream.id(),
                            "Failed to acquire fresh connection for self-healing retry"
                        );
                        return Err(e);
                    }
                }
            }
            Err(e) => return Err(e),
        }
    };

    let upstream_wants_close =
        resp_head.version == http::Version::HTTP_10 || is_connection_close(&resp_head.headers);
    sanitize_headers(&mut resp_head.headers);
    if let Some(req_id) = req.headers.get(&crate::pipeline::X_REQUEST_ID) {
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
    }
    meta.inject_response_headers(&mut resp_head.headers);

    let is_head = req.method == http::Method::HEAD;
    let is_no_body_status = resp_head.status.is_informational()
        || resp_head.status == StatusCode::NO_CONTENT
        || resp_head.status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body_status {
        if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
            drop(lease_guard.commit());
        } else {
            drop(lease_guard);
        }
        conn.upstream_read_buf.clear();
        let resp = Http1ServerResponse::new(
            resp_head.status,
            resp_head.version,
            resp_head.headers,
            Body::Empty,
        );
        conn.send_response(&resp).await?;
        return Ok(());
    }

    let is_http10 = req.version == http::Version::HTTP_10;
    if is_http10 {
        resp_head.version = http::Version::HTTP_10;
        resp_head.headers.remove(http::header::TRANSFER_ENCODING);
        conn.close_requested = true;
        let server_head =
            Http1ServerResponseHead::new(resp_head.status, resp_head.version, resp_head.headers);
        conn.send_parts(&server_head, &Body::Empty).await?;

        let mut client_disconnected = false;
        match resp_framing {
            Http1BodyFraming::Chunked => {
                while let Some(chunk) =
                    read_next_chunk(&mut *lease_guard, &mut conn.upstream_read_buf).await?
                {
                    if let Err(e) = conn.send_raw_bytes(&chunk).await {
                        tracing::debug!(
                            error = %e,
                            "Downstream HTTP/1.0 client disconnected during server streaming"
                        );
                        client_disconnected = true;
                        break;
                    }
                }
            }
            Http1BodyFraming::ContentLength(total_len) => {
                let mut remaining = total_len;
                while remaining > 0 {
                    let to_read = remaining.min(65536);
                    match read_chunk_sized(&mut *lease_guard, &mut conn.upstream_read_buf, to_read)
                        .await?
                    {
                        Some(chunk) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            if let Err(e) = conn.send_raw_bytes(&chunk).await {
                                tracing::debug!(
                                    error = %e,
                                    "Downstream HTTP/1.0 client disconnected during sized server streaming"
                                );
                                client_disconnected = true;
                                break;
                            }
                        }
                        None => {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream response body: premature connection close".into(),
                            ));
                        }
                    }
                }
            }
            Http1BodyFraming::Empty => {}
        }

        if client_disconnected {
            return Err(Http1Outcome::ConnectionClosed);
        }
        if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
            drop(lease_guard.commit());
        } else {
            drop(lease_guard);
        }
        conn.upstream_read_buf.clear();
        return Ok(());
    }

    let server_head =
        Http1ServerResponseHead::new(resp_head.status, resp_head.version, resp_head.headers);
    let mut client_disconnected = false;

    match resp_framing {
        Http1BodyFraming::ContentLength(total_len) => {
            if total_len <= 65536 && conn.upstream_read_buf.len() < total_len {
                let needed = total_len - conn.upstream_read_buf.len();
                conn.upstream_read_buf.reserve(needed);
                while conn.upstream_read_buf.len() < total_len {
                    let n = (*lease_guard)
                        .read_buf(&mut conn.upstream_read_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                    if n == 0 {
                        return Err(Http1Outcome::Parse(
                            "Unexpected EOF while reading upstream response body: premature connection close".into(),
                        ));
                    }
                }
            }

            let available = conn.upstream_read_buf.len().min(total_len);
            if available == total_len {
                if !upstream_wants_close && conn.upstream_read_buf.len() == total_len {
                    drop(lease_guard.commit());
                } else {
                    drop(lease_guard);
                }

                conn.write_buf.clear();
                let force_close = conn.close_requested;
                conn.encode_head(
                    server_head.version,
                    server_head.status,
                    &server_head.headers,
                    Some(total_len),
                    force_close,
                );

                if total_len > 0 {
                    let mut b1 = &conn.write_buf[..];
                    let mut b2 = &conn.upstream_read_buf[..total_len];
                    while !b1.is_empty() || !b2.is_empty() {
                        let bufs = [std::io::IoSlice::new(b1), std::io::IoSlice::new(b2)];
                        let bufs_slice = if b1.is_empty() { &bufs[1..] } else { &bufs[..] };
                        let n = conn
                            .stream
                            .write_vectored(bufs_slice)
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                        if n == 0 {
                            return Err(velda_http1::outcome::Http1Outcome::ConnectionClosed);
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
                    conn.last_bytes_tx += total_len as u64;
                } else {
                    conn.upstream_read_buf.clear();
                    conn.stream
                        .write_all(&conn.write_buf)
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                }
                conn.write_buf.clear();
                conn.recycle_transaction_buffers();
                return Ok(());
            }

            conn.send_chunked_head(&server_head).await?;

            if available > 0 {
                let first_chunk = &conn.upstream_read_buf[..available];
                if let Err(e) = send_chunk(&mut conn.stream, first_chunk).await {
                    tracing::debug!(
                        error = %e,
                        "Downstream client disconnected while writing initial chunk"
                    );
                    client_disconnected = true;
                } else {
                    conn.last_bytes_tx += available as u64;
                }
                conn.upstream_read_buf.advance(available);
                if conn.upstream_read_buf.is_empty() {
                    conn.upstream_read_buf.clear();
                }
            }

            if !client_disconnected {
                let mut remaining = total_len - available;
                while remaining > 0 {
                    let to_read = remaining.min(65536);
                    match read_chunk_sized(&mut *lease_guard, &mut conn.upstream_read_buf, to_read)
                        .await?
                    {
                        Some(chunk) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            if let Err(e) = send_chunk(&mut conn.stream, &chunk).await {
                                tracing::debug!(
                                    error = %e,
                                    "Downstream client disconnected during Content-Length server streaming"
                                );
                                client_disconnected = true;
                                break;
                            }
                            conn.last_bytes_tx += chunk.len() as u64;
                        }
                        None => {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream response body: premature connection close".into(),
                            ));
                        }
                    }
                }
            }
        }
        Http1BodyFraming::Chunked => {
            let mut sent_via_coalesced = false;
            if let Some((wire1, payload1, is_term1)) =
                velda_http1::wire::parse_single_chunk(&conn.upstream_read_buf)?
            {
                sent_via_coalesced = true;
                if is_term1 {
                    conn.upstream_read_buf.advance(wire1);
                    if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                        drop(lease_guard.commit());
                    } else {
                        drop(lease_guard);
                    }
                    conn.upstream_read_buf.clear();
                    let _close = conn.send_head_coalesced(&server_head, None, true).await?;
                    return Ok(());
                }

                let (is_terminated, total_wire) = match velda_http1::wire::parse_single_chunk(
                    &conn.upstream_read_buf[wire1..],
                )? {
                    Some((wire2, _, true)) => (true, wire1 + wire2),
                    _ => (false, wire1),
                };

                conn.last_status = server_head.status.as_u16();
                conn.last_bytes_tx += payload1.len() as u64;
                let close = velda_http1::server::response::send_head_coalesced(
                    &mut conn.stream,
                    &mut conn.write_buf,
                    &server_head,
                    Some(payload1),
                    is_terminated,
                    HeadEncodeOptions {
                        body_len: None,
                        force_close: conn.close_requested,
                        request_id: conn.current_request_id.as_ref(),
                    },
                )
                .await?;
                if close {
                    conn.close_requested = true;
                }
                conn.upstream_read_buf.advance(total_wire);

                if is_terminated {
                    if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                        drop(lease_guard.commit());
                    } else {
                        drop(lease_guard);
                    }
                    conn.upstream_read_buf.clear();
                    return Ok(());
                }

                while let Some(chunk) =
                    read_next_chunk(&mut *lease_guard, &mut conn.upstream_read_buf).await?
                {
                    if let Err(e) = send_chunk(&mut conn.stream, &chunk).await {
                        tracing::debug!(
                            error = %e,
                            "Downstream client disconnected during chunked server streaming"
                        );
                        client_disconnected = true;
                        break;
                    }
                    conn.last_bytes_tx += chunk.len() as u64;
                }
            }

            if !sent_via_coalesced {
                conn.send_chunked_head(&server_head).await?;

                while let Some(chunk) =
                    read_next_chunk(&mut *lease_guard, &mut conn.upstream_read_buf).await?
                {
                    if let Err(e) = send_chunk(&mut conn.stream, &chunk).await {
                        tracing::debug!(
                            error = %e,
                            "Downstream client disconnected during chunked server streaming"
                        );
                        client_disconnected = true;
                        break;
                    }
                    conn.last_bytes_tx += chunk.len() as u64;
                }
            }
        }
        Http1BodyFraming::Empty => {
            conn.send_chunked_head(&server_head).await?;
        }
    }

    if client_disconnected {
        return Err(Http1Outcome::ConnectionClosed);
    }

    if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
        drop(lease_guard.commit());
    } else {
        drop(lease_guard);
    }
    conn.upstream_read_buf.clear();

    send_chunked_end(&mut conn.stream).await?;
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
    let mut uri = http::Uri::builder()
        .scheme(scheme)
        .authority(authority)
        .path_and_query(path_and_query)
        .build()
        .unwrap_or_else(|_| req_head.uri.clone());

    let has_body = !body_bytes.is_empty();
    let (response_future, mut send_stream) = match client
        .send_request_reusable(req_head.method, &mut uri, &mut req_head.headers, !has_body)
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
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &req_head.uri,
            &req_head.headers,
            &mut l7_resp,
        )
        .await;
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

    let req_method = req_head.method;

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

    let mut stream_res = client.send_stream_request(&l7_req).await;
    if let Err(Http3Outcome::ConnectionClosed) = stream_res {
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, _fresh_lease)) = upstream.acquire_fresh(&h3_config).await {
            let (__u_ip, __u_port) = fresh_client.target();
            conn.last_upstream_ip = __u_ip;
            conn.last_upstream_port_be = __u_port;
            stream_res = fresh_client.send_stream_request(&l7_req).await;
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
        velda_plugin::run_post_response_plan(
            &plan.arena,
            post_hooks,
            req_state,
            &l7_req.uri,
            &l7_req.headers,
            &mut l7_resp,
        )
        .await;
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
