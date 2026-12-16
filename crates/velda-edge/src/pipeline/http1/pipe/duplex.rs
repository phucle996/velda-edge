use crate::pipeline::DownstreamMeta;
use crate::upstream::Http1Upstream;
use crate::upstream::Http2Upstream;
use crate::upstream::Http3Upstream;
use crate::upstream::LeaseGuard;
use bytes::Buf;
use bytes::Bytes;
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
use velda_http1::client::response::read_chunk_sized;
use velda_http1::client::response::read_next_chunk;
use velda_http1::client::response::read_response_head;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::request::Http1ServerRequestHead;
use velda_http1::server::response::HeadEncodeOptions;
use velda_http1::server::response::Http1ServerResponse;
use velda_http1::server::response::Http1ServerResponseHead;
use velda_http1::server::response::encode_head;
use velda_http1::server::response::is_connection_close;
use velda_http1::server::response::send_chunked_head;
use velda_http1::wire::ProgressiveChunkDecoder;
use velda_http1::wire::parse_single_chunk;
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
    conn.upstream_read_buf.clear();

    let cfg = *conn.config();
    sanitize_headers(&mut req_head.headers);
    let req_method = req_head.method;

    let idle_timeout = Duration::from_millis(cfg.idle_timeout_ms);
    let target_reserve = cfg.client_body_buffer_size.max(262144);
    let max_body_size = cfg.max_body_size;

    let mut chunked_coalesced_wire_len = 0usize;
    let mut chunked_coalesced_payload_len = 0usize;
    let is_fully_buffered_request = match framing {
        Http1BodyFraming::Empty => true,
        Http1BodyFraming::ContentLength(total_len) => conn.read_buf.len() >= total_len,
        Http1BodyFraming::Chunked => {
            let mut wire_len = 0usize;
            let mut payload_len = 0usize;
            let mut has_term = false;
            while wire_len < conn.read_buf.len() {
                match parse_single_chunk(&conn.read_buf[wire_len..]) {
                    Ok(Some((needed, payload, is_term))) => {
                        wire_len += needed;
                        payload_len += payload.len();
                        if is_term {
                            has_term = true;
                            chunked_coalesced_wire_len = wire_len;
                            chunked_coalesced_payload_len = payload_len;
                            break;
                        }
                    }
                    _ => break,
                }
            }
            has_term
        }
    };

    if is_fully_buffered_request {
        match framing {
            Http1BodyFraming::Empty => {
                velda_http1::server::connection::tee_end(&mut conn.body_tee);
                velda_http1::client::request::encode_request_head(
                    &req_head.method,
                    &req_head.uri,
                    &req_head.headers,
                    Some(0),
                    &mut conn.upstream_write_buf,
                );
            }
            Http1BodyFraming::ContentLength(total_len) => {
                if conn.body_tee.is_some() {
                    if total_len > 0 {
                        velda_http1::server::connection::tee_chunk(
                            &mut conn.body_tee,
                            bytes::Bytes::copy_from_slice(&conn.read_buf[..total_len]),
                        );
                    }
                    velda_http1::server::connection::tee_end(&mut conn.body_tee);
                }
                velda_http1::client::request::encode_request_head(
                    &req_head.method,
                    &req_head.uri,
                    &req_head.headers,
                    Some(total_len),
                    &mut conn.upstream_write_buf,
                );
                if total_len > 0 {
                    conn.upstream_write_buf
                        .extend_from_slice(&conn.read_buf[..total_len]);
                    conn.read_buf.advance(total_len);
                    conn.last_bytes_rx += total_len as u64;
                }
            }
            Http1BodyFraming::Chunked => {
                if conn.body_tee.is_some() {
                    let mut pos = 0usize;
                    while pos < chunked_coalesced_wire_len {
                        if let Ok(Some((needed, payload, is_term))) =
                            parse_single_chunk(&conn.read_buf[pos..chunked_coalesced_wire_len])
                        {
                            pos += needed;
                            if !payload.is_empty() {
                                velda_http1::server::connection::tee_chunk(
                                    &mut conn.body_tee,
                                    bytes::Bytes::copy_from_slice(payload),
                                );
                            }
                            if is_term {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    velda_http1::server::connection::tee_end(&mut conn.body_tee);
                }
                velda_http1::client::request::encode_request_head_chunked(
                    &req_head,
                    &mut conn.upstream_write_buf,
                );
                if chunked_coalesced_wire_len > 0 {
                    conn.upstream_write_buf
                        .extend_from_slice(&conn.read_buf[..chunked_coalesced_wire_len]);
                    conn.read_buf.advance(chunked_coalesced_wire_len);
                    conn.last_bytes_rx += chunked_coalesced_payload_len as u64;
                }
            }
        }

        lease_guard
            .write_all(&conn.upstream_write_buf)
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        conn.upstream_write_buf.clear();

        let (mut resp_head, resp_framing) =
            read_response_head(&mut *lease_guard, &mut conn.upstream_read_buf, &cfg).await?;
        let upstream_wants_close =
            resp_head.version == http::Version::HTTP_10 || is_connection_close(&resp_head.headers);
        sanitize_headers(&mut resp_head.headers);
        if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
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
                &req_head.uri,
                &req_head.headers,
                &mut l7_resp,
            )
            .await;
            resp_head.status = l7_resp.status;
            resp_head.headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut resp_head.headers);

        let is_head = req_method == http::Method::HEAD;
        let is_no_body = is_head
            || resp_head.status.is_informational()
            || resp_head.status == StatusCode::NO_CONTENT
            || resp_head.status == StatusCode::NOT_MODIFIED;

        let server_head =
            Http1ServerResponseHead::new(resp_head.status, resp_head.version, resp_head.headers);
        conn.last_status = server_head.status.as_u16();

        if is_no_body {
            if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                drop(lease_guard.commit());
            } else {
                drop(lease_guard);
            }
            conn.upstream_read_buf.clear();
            let close = velda_http1::server::response::send_parts(
                &mut conn.stream,
                &mut conn.write_buf,
                server_head.version,
                server_head.status,
                &server_head.headers,
                &Body::Empty,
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
            return Ok(());
        }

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
                                "Unexpected EOF while reading upstream response body".into(),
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
                        conn.last_bytes_tx += total_len as u64;
                    } else {
                        conn.upstream_read_buf.clear();
                        conn.stream
                            .write_all(&conn.write_buf)
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                    }
                    conn.write_buf.clear();
                    return Ok(());
                }

                conn.send_chunked_head(&server_head).await?;
                if available > 0 {
                    let first_chunk = conn.upstream_read_buf.split_to(available).freeze();
                    send_chunk(&mut conn.stream, &first_chunk).await?;
                    conn.last_bytes_tx += available as u64;
                }
                let mut remaining = total_len - available;
                while remaining > 0 {
                    let to_read = remaining.min(262144);
                    match read_chunk_sized(&mut *lease_guard, &mut conn.upstream_read_buf, to_read)
                        .await?
                    {
                        Some(chunk) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            send_chunk(&mut conn.stream, &chunk).await?;
                            conn.last_bytes_tx += chunk.len() as u64;
                        }
                        None => {
                            return Err(Http1Outcome::Parse("Unexpected EOF".into()));
                        }
                    }
                }
                if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                    drop(lease_guard.commit());
                } else {
                    drop(lease_guard);
                }
                conn.upstream_read_buf.clear();
                send_chunked_end(&mut conn.stream).await?;
                return Ok(());
            }
            Http1BodyFraming::Chunked => {
                let mut sent_via_coalesced = false;
                if let Some((wire1, payload1, is_term1)) =
                    parse_single_chunk(&conn.upstream_read_buf)?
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

                    let (is_terminated, total_wire) =
                        match parse_single_chunk(&conn.upstream_read_buf[wire1..])? {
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
                }

                if !sent_via_coalesced {
                    conn.send_chunked_head(&server_head).await?;
                }
                while let Some(chunk) =
                    read_next_chunk(&mut *lease_guard, &mut conn.upstream_read_buf).await?
                {
                    send_chunk(&mut conn.stream, &chunk).await?;
                    conn.last_bytes_tx += chunk.len() as u64;
                }
                if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                    drop(lease_guard.commit());
                } else {
                    drop(lease_guard);
                }
                conn.upstream_read_buf.clear();
                send_chunked_end(&mut conn.stream).await?;
                return Ok(());
            }
            Http1BodyFraming::Empty => {
                if !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                    drop(lease_guard.commit());
                } else {
                    drop(lease_guard);
                }
                conn.upstream_read_buf.clear();
                conn.last_status = server_head.status.as_u16();
                let close = velda_http1::server::response::send_parts(
                    &mut conn.stream,
                    &mut conn.write_buf,
                    server_head.version,
                    server_head.status,
                    &server_head.headers,
                    &Body::Empty,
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
                return Ok(());
            }
        }
    }

    let mut body_tee = conn.body_tee.take();
    let (mut down_read, mut down_write) = tokio::io::split(&mut conn.stream);
    let (mut up_read, mut up_write) = tokio::io::split(&mut *lease_guard);

    let Http1ServerConnection {
        ref mut read_buf,
        ref mut write_buf,
        ref mut upstream_read_buf,
        ref mut upstream_write_buf,
        ref mut close_requested,
        ref mut last_status,
        ref mut last_bytes_rx,
        ref mut last_bytes_tx,
        ..
    } = *conn;

    let (resp_done_tx, mut resp_done_rx) = tokio::sync::oneshot::channel::<()>();
    let mut upload_finished = framing == Http1BodyFraming::Empty;
    let req_id = req_head
        .headers
        .get(&crate::pipeline::X_REQUEST_ID)
        .cloned();

    let upload_task = async {
        let mut early_response = false;

        match framing {
            Http1BodyFraming::Chunked => {
                velda_http1::client::request::encode_request_head_chunked(
                    &req_head,
                    upstream_write_buf,
                );

                let mut total_req_bytes = 0usize;
                let mut sent_terminal = false;

                let mut coalesced_wire_len = 0usize;
                let mut coalesced_payload_bytes = 0usize;
                while coalesced_wire_len < read_buf.len() {
                    match parse_single_chunk(&read_buf[coalesced_wire_len..])? {
                        Some((needed, payload, is_terminal)) => {
                            coalesced_wire_len += needed;
                            coalesced_payload_bytes += payload.len();
                            if !payload.is_empty() && body_tee.is_some() {
                                velda_http1::server::connection::tee_chunk(
                                    &mut body_tee,
                                    bytes::Bytes::copy_from_slice(payload),
                                );
                            }
                            if is_terminal {
                                sent_terminal = true;
                                break;
                            }
                        }
                        None => break,
                    }
                }

                if coalesced_wire_len > 0 {
                    total_req_bytes += coalesced_payload_bytes;
                    if total_req_bytes > max_body_size {
                        return Err(Http1Outcome::PayloadTooLarge(total_req_bytes));
                    }
                    *last_bytes_rx += coalesced_payload_bytes as u64;
                    upstream_write_buf.extend_from_slice(&read_buf[..coalesced_wire_len]);
                    let remaining_len = read_buf.len() - coalesced_wire_len;
                    if remaining_len == 0 {
                        read_buf.clear();
                    } else {
                        read_buf.advance(coalesced_wire_len);
                    }
                }

                up_write
                    .write_all(upstream_write_buf)
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                upstream_write_buf.clear();

                if sent_terminal {
                    velda_http1::server::connection::tee_end(&mut body_tee);
                    upload_finished = true;
                } else {
                    loop {
                        if !early_response && resp_done_rx.try_recv().is_ok() {
                            early_response = true;
                        }

                        let mut wire_len = 0usize;
                        let mut payload_bytes = 0usize;
                        let mut reached_terminal = false;

                        while wire_len < read_buf.len() {
                            match parse_single_chunk(&read_buf[wire_len..])? {
                                Some((needed, payload, is_terminal)) => {
                                    wire_len += needed;
                                    payload_bytes += payload.len();
                                    if !payload.is_empty() && body_tee.is_some() {
                                        velda_http1::server::connection::tee_chunk(
                                            &mut body_tee,
                                            bytes::Bytes::copy_from_slice(payload),
                                        );
                                    }
                                    if is_terminal {
                                        reached_terminal = true;
                                        break;
                                    }
                                }
                                None => break,
                            }
                        }

                        if wire_len > 0 {
                            total_req_bytes = total_req_bytes
                                .checked_add(payload_bytes)
                                .ok_or(Http1Outcome::PayloadTooLarge(usize::MAX))?;
                            if total_req_bytes > max_body_size {
                                return Err(Http1Outcome::PayloadTooLarge(total_req_bytes));
                            }
                            *last_bytes_rx += payload_bytes as u64;

                            if !early_response {
                                tokio::select! {
                                    biased;
                                    _ = &mut resp_done_rx => {
                                        early_response = true;
                                    }
                                    write_res = up_write.write_all(&read_buf[..wire_len]) => {
                                        write_res.map_err(velda_http1::Http1Outcome::Io)?;
                                    }
                                }
                            }

                            let remaining_len = read_buf.len() - wire_len;
                            if remaining_len == 0 {
                                read_buf.clear();
                            } else {
                                read_buf.advance(wire_len);
                            }

                            if reached_terminal {
                                sent_terminal = true;
                                break;
                            }
                            continue;
                        }

                        if read_buf.capacity() - read_buf.len() < target_reserve {
                            read_buf.reserve(target_reserve);
                        }

                        let bytes_read = if !early_response {
                            tokio::select! {
                                biased;
                                _ = &mut resp_done_rx => {
                                    early_response = true;
                                    break;
                                }
                                res = tokio::time::timeout(idle_timeout, down_read.read_buf(read_buf)) => {
                                    match res {
                                        Ok(res) => res.map_err(velda_http1::Http1Outcome::Io)?,
                                        Err(_) => return Err(Http1Outcome::Timeout),
                                    }
                                }
                            }
                        } else {
                            break;
                        };

                        if bytes_read == 0 {
                            if read_buf.is_empty() {
                                break;
                            } else {
                                return Err(Http1Outcome::Parse(
                                    "Unexpected EOF while reading chunked body".into(),
                                ));
                            }
                        }
                    }

                    if sent_terminal {
                        velda_http1::server::connection::tee_end(&mut body_tee);
                        upload_finished = true;
                    }
                    if !early_response {
                        if !sent_terminal {
                            send_chunked_end(&mut up_write).await?;
                        }
                        up_write
                            .flush()
                            .await
                            .map_err(velda_http1::Http1Outcome::Io)?;
                    }
                }
            }
            Http1BodyFraming::ContentLength(total_len) => {
                velda_http1::client::request::encode_request_head(
                    &req_head.method,
                    &req_head.uri,
                    &req_head.headers,
                    Some(total_len),
                    upstream_write_buf,
                );

                let mut remaining = total_len;
                let initial_avail = read_buf.len().min(remaining);
                if initial_avail > 0 {
                    if body_tee.is_some() {
                        velda_http1::server::connection::tee_chunk(
                            &mut body_tee,
                            bytes::Bytes::copy_from_slice(&read_buf[..initial_avail]),
                        );
                    }
                    upstream_write_buf.extend_from_slice(&read_buf[..initial_avail]);
                    read_buf.advance(initial_avail);
                    remaining -= initial_avail;
                    *last_bytes_rx += initial_avail as u64;
                }

                up_write
                    .write_all(upstream_write_buf)
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                upstream_write_buf.clear();

                while remaining > 0 {
                    if !early_response && resp_done_rx.try_recv().is_ok() {
                        early_response = true;
                    }

                    let available = read_buf.len().min(remaining);
                    if available > 0 {
                        if body_tee.is_some() {
                            velda_http1::server::connection::tee_chunk(
                                &mut body_tee,
                                bytes::Bytes::copy_from_slice(&read_buf[..available]),
                            );
                        }
                        if !early_response {
                            tokio::select! {
                                biased;
                                _ = &mut resp_done_rx => {
                                    early_response = true;
                                }
                                write_res = up_write.write_all(&read_buf[..available]) => {
                                    write_res.map_err(velda_http1::Http1Outcome::Io)?;
                                }
                            }
                        }
                        read_buf.advance(available);
                        remaining -= available;
                        *last_bytes_rx += available as u64;
                        if remaining == 0 {
                            break;
                        }
                        continue;
                    }

                    if read_buf.capacity() - read_buf.len() < target_reserve {
                        read_buf.reserve(target_reserve);
                    }

                    let bytes_read = if !early_response {
                        tokio::select! {
                            biased;
                            _ = &mut resp_done_rx => {
                                early_response = true;
                                break;
                            }
                            res = tokio::time::timeout(idle_timeout, down_read.read_buf(read_buf)) => {
                                match res {
                                    Ok(res) => res.map_err(velda_http1::Http1Outcome::Io)?,
                                    Err(_) => return Err(Http1Outcome::Timeout),
                                }
                            }
                        }
                    } else {
                        break;
                    };

                    if bytes_read == 0 {
                        break;
                    }
                }

                if remaining == 0 {
                    velda_http1::server::connection::tee_end(&mut body_tee);
                    upload_finished = true;
                }
                if !early_response {
                    up_write
                        .flush()
                        .await
                        .map_err(velda_http1::Http1Outcome::Io)?;
                }
            }
            Http1BodyFraming::Empty => {
                velda_http1::server::connection::tee_end(&mut body_tee);
                velda_http1::client::request::encode_request_head(
                    &req_head.method,
                    &req_head.uri,
                    &req_head.headers,
                    Some(0),
                    upstream_write_buf,
                );
                up_write
                    .write_all(upstream_write_buf)
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                up_write
                    .flush()
                    .await
                    .map_err(velda_http1::Http1Outcome::Io)?;
                upstream_write_buf.clear();
            }
        }

        Ok::<bool, Http1Outcome>(early_response)
    };

    let download_task = async {
        let (mut resp_head, resp_framing) =
            read_response_head(&mut up_read, upstream_read_buf, &cfg).await?;
        let upstream_wants_close =
            resp_head.version == http::Version::HTTP_10 || is_connection_close(&resp_head.headers);
        sanitize_headers(&mut resp_head.headers);
        if let Some(ref rid) = req_id {
            resp_head
                .headers
                .insert(crate::pipeline::X_REQUEST_ID, rid.clone());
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
                &req_head.uri,
                &req_head.headers,
                &mut l7_resp,
            )
            .await;
            resp_head.status = l7_resp.status;
            resp_head.headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut resp_head.headers);

        let is_head = req_method == http::Method::HEAD;
        let is_no_body_status = resp_head.status.is_informational()
            || resp_head.status == StatusCode::NO_CONTENT
            || resp_head.status == StatusCode::NOT_MODIFIED;

        if is_head || is_no_body_status {
            *last_status = resp_head.status.as_u16();
            let close = velda_http1::server::response::send_parts(
                &mut down_write,
                write_buf,
                resp_head.version,
                resp_head.status,
                &resp_head.headers,
                &Body::Empty,
                HeadEncodeOptions {
                    body_len: None,
                    force_close: *close_requested,
                    request_id: req_id.as_ref(),
                },
            )
            .await?;
            if close {
                *close_requested = true;
            }
            let _ = resp_done_tx.send(());
            return Ok::<bool, Http1Outcome>(upstream_wants_close);
        }

        let server_head =
            Http1ServerResponseHead::new(resp_head.status, resp_head.version, resp_head.headers);
        *last_status = server_head.status.as_u16();

        match resp_framing {
            Http1BodyFraming::ContentLength(total_len) => {
                let available = upstream_read_buf.len().min(total_len);
                if available == total_len {
                    let body_slice = if total_len > 0 {
                        Some(&upstream_read_buf[..total_len])
                    } else {
                        None
                    };
                    let close = velda_http1::server::response::send_head_coalesced(
                        &mut down_write,
                        write_buf,
                        &server_head,
                        body_slice,
                        true,
                        HeadEncodeOptions::new()
                            .with_force_close(*close_requested)
                            .with_request_id(req_id.as_ref()),
                    )
                    .await?;
                    if close {
                        *close_requested = true;
                    }
                    if total_len > 0 {
                        upstream_read_buf.advance(total_len);
                        *last_bytes_tx += total_len as u64;
                    }
                    let _ = resp_done_tx.send(());
                    return Ok(upstream_wants_close);
                }

                let close = velda_http1::server::response::send_chunked_head(
                    &mut down_write,
                    write_buf,
                    server_head.version,
                    server_head.status,
                    &server_head.headers,
                    HeadEncodeOptions::new()
                        .with_force_close(*close_requested)
                        .with_request_id(req_id.as_ref()),
                )
                .await?;
                if close {
                    *close_requested = true;
                }

                if available > 0 {
                    let first_chunk = upstream_read_buf.split_to(available).freeze();
                    send_chunk(&mut down_write, &first_chunk).await?;
                    *last_bytes_tx += available as u64;
                }

                let mut remaining = total_len - available;
                while remaining > 0 {
                    let to_read = remaining.min(262144);
                    match read_chunk_sized(&mut up_read, upstream_read_buf, to_read).await? {
                        Some(chunk) => {
                            remaining = remaining.saturating_sub(chunk.len());
                            send_chunk(&mut down_write, &chunk).await?;
                            *last_bytes_tx += chunk.len() as u64;
                        }
                        None => {
                            return Err(Http1Outcome::Parse(
                                "Unexpected EOF while reading upstream response body".into(),
                            ));
                        }
                    }
                }
            }
            Http1BodyFraming::Chunked => {
                let mut sent_via_coalesced = false;
                if let Some((wire1, payload1, is_term1)) = parse_single_chunk(upstream_read_buf)? {
                    sent_via_coalesced = true;
                    if is_term1 {
                        upstream_read_buf.advance(wire1);
                        let close = velda_http1::server::response::send_head_coalesced(
                            &mut down_write,
                            write_buf,
                            &server_head,
                            None,
                            true,
                            HeadEncodeOptions::new()
                                .with_force_close(*close_requested)
                                .with_request_id(req_id.as_ref()),
                        )
                        .await?;
                        if close {
                            *close_requested = true;
                        }
                        let _ = resp_done_tx.send(());
                        return Ok(upstream_wants_close);
                    }

                    let (is_terminated, total_wire) =
                        match parse_single_chunk(&upstream_read_buf[wire1..])? {
                            Some((wire2, _, true)) => (true, wire1 + wire2),
                            _ => (false, wire1),
                        };

                    *last_bytes_tx += payload1.len() as u64;
                    let close = velda_http1::server::response::send_head_coalesced(
                        &mut down_write,
                        write_buf,
                        &server_head,
                        Some(payload1),
                        is_terminated,
                        HeadEncodeOptions::new()
                            .with_force_close(*close_requested)
                            .with_request_id(req_id.as_ref()),
                    )
                    .await?;
                    if close {
                        *close_requested = true;
                    }
                    upstream_read_buf.advance(total_wire);

                    if is_terminated {
                        let _ = resp_done_tx.send(());
                        return Ok(upstream_wants_close);
                    }
                }

                if !sent_via_coalesced {
                    let close = velda_http1::server::response::send_chunked_head(
                        &mut down_write,
                        write_buf,
                        server_head.version,
                        server_head.status,
                        &server_head.headers,
                        HeadEncodeOptions::new()
                            .with_force_close(*close_requested)
                            .with_request_id(req_id.as_ref()),
                    )
                    .await?;
                    if close {
                        *close_requested = true;
                    }
                }

                while let Some(chunk) = read_next_chunk(&mut up_read, upstream_read_buf).await? {
                    send_chunk(&mut down_write, &chunk).await?;
                    *last_bytes_tx += chunk.len() as u64;
                }
            }
            Http1BodyFraming::Empty => {
                let close = velda_http1::server::response::send_chunked_head(
                    &mut down_write,
                    write_buf,
                    server_head.version,
                    server_head.status,
                    &server_head.headers,
                    HeadEncodeOptions::new()
                        .with_force_close(*close_requested)
                        .with_request_id(req_id.as_ref()),
                )
                .await?;
                if close {
                    *close_requested = true;
                }
            }
        }

        send_chunked_end(&mut down_write).await?;
        down_write
            .flush()
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        let _ = resp_done_tx.send(());
        Ok::<bool, Http1Outcome>(upstream_wants_close)
    };

    let duplex_res = tokio::try_join!(upload_task, download_task);
    if !upload_finished {
        conn.close_requested = true;
    }
    match duplex_res {
        Ok((early_response, upstream_wants_close)) => {
            if !early_response && !upstream_wants_close && conn.upstream_read_buf.is_empty() {
                drop(lease_guard.commit());
            }
            conn.upstream_read_buf.clear();
            Ok(())
        }
        Err(e) => Err(e),
    }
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

    let mut body_tee = conn.body_tee.take();

    let h2_config = Http2Config::auto();

    let (client, lease) = match upstream.acquire(&h2_config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/2 client for duplex stream"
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

    let is_eos = framing == Http1BodyFraming::Empty;
    let (response_future, mut send_stream) = match client
        .send_request_reusable(req_head.method, &mut uri, &mut req_head.headers, is_eos)
        .await
    {
        Ok(parts) => parts,
        Err(e) => {
            tracing::warn!(error = %e, "Failed to initiate HTTP/2 duplex stream");
            let err_resp = Http1ServerResponse::from_bytes(
                StatusCode::BAD_GATEWAY,
                format!("502 Bad Gateway: {e}\n").into_bytes(),
            );
            conn.close_requested = true;
            let _ = conn.send_response(&err_resp).await;
            return Err(Http1Outcome::ConnectionClosed);
        }
    };

    let req_id_val = conn.current_request_id.clone();
    let should_close = conn.close_requested;

    let (mut client_read, mut client_write) = tokio::io::split(&mut conn.stream);
    let read_buf = &mut conn.read_buf;
    let last_status = &mut conn.last_status;
    let last_bytes_rx = &mut conn.last_bytes_rx;
    let last_bytes_tx = &mut conn.last_bytes_tx;

    let (resp_done_tx, mut resp_done_rx) = tokio::sync::oneshot::channel::<()>();
    let mut upload_finished = is_eos;

    let upload_task = async {
        if is_eos {
            return Ok::<(), Http1Outcome>(());
        }

        match framing {
            Http1BodyFraming::Chunked => {
                let mut decoder = ProgressiveChunkDecoder::new();
                const TARGET_RESERVE: usize = 65536;
                loop {
                    if resp_done_rx.try_recv().is_ok() {
                        break;
                    }

                    while let Some(chunk) = decoder.decode_step(read_buf)? {
                        *last_bytes_rx += chunk.len() as u64;
                        velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
                        send_stream
                            .send_chunk(chunk, false)
                            .await
                            .map_err(|_| Http1Outcome::ConnectionClosed)?;
                    }

                    if decoder.is_done() {
                        upload_finished = true;
                        break;
                    }

                    if read_buf.capacity().saturating_sub(read_buf.len()) < TARGET_RESERVE {
                        read_buf.reserve(TARGET_RESERVE);
                    }
                    tokio::select! {
                        biased;
                        _ = &mut resp_done_rx => break,
                        res = client_read.read_buf(read_buf) => {
                            let n = res.map_err(velda_http1::Http1Outcome::Io)?;
                            if n == 0 {
                                if decoder.is_done() {
                                    upload_finished = true;
                                    break;
                                } else {
                                    return Err(Http1Outcome::Parse(
                                        "Unexpected EOF while reading chunked body".into(),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            Http1BodyFraming::ContentLength(total_len) => {
                let mut remaining = total_len;
                while remaining > 0 {
                    if resp_done_rx.try_recv().is_ok() {
                        break;
                    }

                    let available = read_buf.len();
                    if available > 0 {
                        let chunk_len = available.min(remaining);
                        let chunk = read_buf.split_to(chunk_len).freeze();
                        remaining = remaining.saturating_sub(chunk_len);
                        *last_bytes_rx += chunk_len as u64;
                        velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
                        send_stream
                            .send_chunk(chunk, false)
                            .await
                            .map_err(|_| Http1Outcome::ConnectionClosed)?;
                        continue;
                    }

                    let to_read = remaining.min(65536);
                    if read_buf.capacity().saturating_sub(read_buf.len()) < to_read {
                        read_buf.reserve(to_read);
                    }

                    tokio::select! {
                        biased;
                        _ = &mut resp_done_rx => break,
                        res = client_read.read_buf(read_buf) => {
                            let n = res.map_err(velda_http1::Http1Outcome::Io)?;
                            if n == 0 {
                                break;
                            }
                            let chunk_len = n.min(remaining);
                            let chunk = read_buf.split_to(chunk_len).freeze();
                            remaining = remaining.saturating_sub(chunk_len);
                            *last_bytes_rx += chunk_len as u64;
                            velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
                            send_stream
                                .send_chunk(chunk, false)
                                .await
                                .map_err(|_| Http1Outcome::ConnectionClosed)?;
                        }
                    }
                }
                if remaining == 0 {
                    upload_finished = true;
                }
            }
            Http1BodyFraming::Empty => {
                upload_finished = true;
            }
        }

        if upload_finished {
            velda_http1::server::connection::tee_end(&mut body_tee);
        }
        let _ = send_stream.send_data(Bytes::new(), true);
        Ok::<(), Http1Outcome>(())
    };

    let download_task = async {
        let mut response = response_future
            .await
            .map_err(|_| Http1Outcome::ConnectionClosed)?;
        let mut resp_headers = response.headers;
        if let Some(req_id) = req_head.headers.get(&crate::pipeline::X_REQUEST_ID) {
            resp_headers.insert_bypass(crate::pipeline::X_REQUEST_ID, req_id.clone());
        }

        let mut resp_status = response.status;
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
                &req_head.uri,
                &req_head.headers,
                &mut l7_resp,
            )
            .await;
            resp_status = l7_resp.status;
            resp_headers = l7_resp.headers;
        }
        meta.inject_response_headers(&mut resp_headers);
        *last_status = resp_status.as_u16();

        let is_no_body_status = resp_status.is_informational()
            || resp_status == http::StatusCode::NO_CONTENT
            || resp_status == http::StatusCode::NOT_MODIFIED;
        if is_no_body_status {
            let mut write_buf = bytes::BytesMut::with_capacity(256);
            encode_head(
                http::Version::HTTP_11,
                resp_status,
                &resp_headers,
                HeadEncodeOptions {
                    body_len: Some(0),
                    force_close: should_close,
                    request_id: req_id_val.as_ref(),
                },
                &mut write_buf,
            );
            client_write
                .write_all(&write_buf)
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            client_write
                .flush()
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            let _ = resp_done_tx.send(());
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
                match response
                    .body
                    .recv_chunk()
                    .await
                    .map_err(|_| Http1Outcome::ConnectionClosed)?
                {
                    Some(chunk) => body_buf.extend_from_slice(&chunk),
                    None => break,
                }
            }
            let mut write_buf = bytes::BytesMut::with_capacity(256 + body_buf.len());
            encode_head(
                http::Version::HTTP_11,
                resp_status,
                &resp_headers,
                HeadEncodeOptions {
                    body_len: Some(body_buf.len()),
                    force_close: should_close,
                    request_id: req_id_val.as_ref(),
                },
                &mut write_buf,
            );
            write_buf.extend_from_slice(&body_buf);
            client_write
                .write_all(&write_buf)
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            client_write
                .flush()
                .await
                .map_err(velda_http1::Http1Outcome::Io)?;
            *last_bytes_tx += body_buf.len() as u64;
            let _ = resp_done_tx.send(());
            return Ok::<(), Http1Outcome>(());
        }

        let mut write_buf = bytes::BytesMut::with_capacity(512);
        send_chunked_head(
            &mut client_write,
            &mut write_buf,
            http::Version::HTTP_11,
            resp_status,
            &resp_headers,
            HeadEncodeOptions {
                body_len: None,
                force_close: should_close,
                request_id: req_id_val.as_ref(),
            },
        )
        .await?;

        while let Some(chunk) = response
            .body
            .recv_chunk()
            .await
            .map_err(|_| Http1Outcome::ConnectionClosed)?
        {
            send_chunk(&mut client_write, &chunk).await?;
            *last_bytes_tx += chunk.len() as u64;
        }

        send_chunked_end(&mut client_write).await?;
        client_write
            .flush()
            .await
            .map_err(velda_http1::Http1Outcome::Io)?;
        let _ = resp_done_tx.send(());
        Ok::<(), Http1Outcome>(())
    };

    let duplex_res = tokio::try_join!(upload_task, download_task);
    if !upload_finished {
        conn.close_requested = true;
    }
    duplex_res.map(|_| ())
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
                    // SAFETY: poll_read initialized the first n bytes of conn.read_buf.spare_capacity_mut().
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
            req_head.method,
            &req_head.uri,
            &req_head.headers,
            initial_chunk.as_deref(),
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
                    req_head.method,
                    &req_head.uri,
                    &req_head.headers,
                    initial_chunk.as_deref(),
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
    let mut upload_finished = initial_is_fin;
    if let Some(ref chunk) = initial_chunk {
        velda_http1::server::connection::tee_chunk(&mut body_tee, chunk.clone());
    }
    if initial_is_fin {
        velda_http1::server::connection::tee_end(&mut body_tee);
    }

    let upload_task = async {
        if initial_is_fin {
            upload_finished = true;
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
                        upload_finished = true;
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
                            upload_finished = true;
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
                    upload_finished = true;
                }
            }
            Http1BodyFraming::Empty => {
                upload_finished = true;
            }
        }

        if upload_finished {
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
            velda_plugin::run_post_response_plan(
                &plan.arena,
                post_hooks,
                req_state,
                &req_head.uri,
                &req_head.headers,
                &mut l7_resp,
            )
            .await;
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
    if !upload_finished {
        conn.close_requested = true;
    }
    duplex_res.map(|_| ())
}
