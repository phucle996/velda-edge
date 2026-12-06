use crate::pipeline::PipeOutcome;
use crate::upstream::GrpcTcpUpstream;
use crate::upstream::GrpcUdpUpstream;
use crate::upstream::grpc::GrpcRdmaUpstream;
use bytes::Bytes;
use bytes::BytesMut;
use std::sync::Arc;
use std::time::Duration;
use velda_core::Body;
use velda_core::L7Request;
use velda_core::L7Response;
use velda_grpc::GrpcStatus;
use velda_grpc::config::GrpcConfig;
use velda_grpc::outcome::GrpcOutcome;
use velda_grpc::tcp::client::connector::GrpcUpstreamConnector;
use velda_grpc::tcp::server::responder::GrpcResponder;
use velda_grpc::tcp::server::stream::GrpcServerStream;
use velda_grpc::udp::client::connector::GrpcUdpClient;
use velda_http2::server::request::Http2ServerRequestHead;

async fn pipe_buffered_tcp(
    head: &Http2ServerRequestHead,
    req_data: &Bytes,
    respond: &mut GrpcResponder,
    connector: &mut GrpcUpstreamConnector,
    config: &GrpcConfig,
) -> Result<(u64, velda_grpc::GrpcStatus), GrpcOutcome> {
    let timeout = Duration::from_millis(config.max_call_duration_ms);

    let workflow = async {
        let has_body = !req_data.is_empty();

        let (upstream_resp_fut, mut upstream_send_stream) = connector
            .open_stream(
                head.method.clone(),
                head.uri.clone(),
                head.headers.clone(),
                !has_body,
            )
            .await?;

        if has_body {
            upstream_send_stream
                .send_chunk(req_data.clone(), true)
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        let mut response = upstream_resp_fut.await.map_err(GrpcOutcome::from_http2)?;

        let mut grpc_status = response
            .headers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u8>().ok())
            .map(velda_grpc::GrpcStatus::from_u8)
            .unwrap_or(velda_grpc::GrpcStatus::Ok);

        let is_end_of_stream = response.body.is_end_stream();
        let Some(mut downstream_send_stream) =
            respond.send_response_headers(response.status, &response.headers, is_end_of_stream)?
        else {
            return Ok((0, grpc_status));
        };

        let mut resp_len = 0;

        let mut has_trailers = false;
        let mut checked_resp_lpm = false;
        let mut resp_head = BytesMut::new();

        while let Some(chunk) = response
            .body
            .recv_chunk()
            .await
            .map_err(GrpcOutcome::from_http2)?
        {
            let len = chunk.len();
            resp_len += len;

            if !checked_resp_lpm {
                resp_head.extend_from_slice(&chunk);
                if resp_head.len() >= 5 {
                    let declared_len = u32::from_be_bytes([
                        resp_head[1],
                        resp_head[2],
                        resp_head[3],
                        resp_head[4],
                    ]) as usize;
                    if declared_len > config.max_message_size {
                        return Err(GrpcOutcome::PayloadTooLarge(declared_len));
                    }
                    checked_resp_lpm = true;
                }
            }

            if resp_len > config.max_message_size + 5 {
                return Err(GrpcOutcome::PayloadTooLarge(resp_len));
            }

            downstream_send_stream
                .send_chunk(chunk)
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        if let Some(trailers) = response
            .body
            .trailers()
            .await
            .map_err(GrpcOutcome::from_http2)?
        {
            if let Some(code) = trailers
                .get("grpc-status")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u8>().ok())
                .map(velda_grpc::GrpcStatus::from_u8)
            {
                grpc_status = code;
            }
            downstream_send_stream
                .send_trailers(trailers)
                .map_err(GrpcOutcome::from_http2)?;
            has_trailers = true;
        }

        if !has_trailers {
            downstream_send_stream
                .finish()
                .map_err(GrpcOutcome::from_http2)?;
        }

        Ok((resp_len as u64, grpc_status))
    };

    match tokio::time::timeout(timeout, workflow).await {
        Ok(res) => res,
        Err(_) => {
            let _ = respond.send_trailers_only(
                GrpcStatus::DeadlineExceeded,
                Some("gRPC call duration deadline exceeded"),
            );
            Err(GrpcOutcome::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "gRPC call timed out",
            )))
        }
    }
}

pub(crate) async fn serve_tcp(
    mut server_stream: GrpcServerStream,
    upstream: &Arc<GrpcTcpUpstream>,
    config: &GrpcConfig,
) -> PipeOutcome {
    let req_data = match server_stream
        .read_raw_message(config.max_message_size)
        .await
    {
        Ok(data) => data,
        Err(_) => {
            let _ = server_stream.respond.send_trailers_only(
                GrpcStatus::ResourceExhausted,
                Some("request message size exceeds limit"),
            );
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::ResourceExhausted,
                0,
                0,
                None,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };
    let bytes_rx = req_data.len() as u64;

    let mut client = match upstream.acquire(config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream gRPC over TCP connection"
            );
            let _ = server_stream
                .respond
                .send_trailers_only(GrpcStatus::Unavailable, Some("upstream unavailable"));
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::Unavailable,
                bytes_rx,
                0,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let mut upstream_addr = client.target();

    let mut res = pipe_buffered_tcp(
        &server_stream.head,
        &req_data,
        &mut server_stream.respond,
        &mut client,
        config,
    )
    .await;

    if let Err(ref e) = res
        && e.is_stale_or_refused()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            error = %e,
            "gRPC upstream connection dropped or refused; self-healing with fresh connection"
        );
        if let Ok(mut fresh_client) = upstream.acquire_fresh(config).await {
            upstream_addr = fresh_client.target();
            res = pipe_buffered_tcp(
                &server_stream.head,
                &req_data,
                &mut server_stream.respond,
                &mut fresh_client,
                config,
            )
            .await;
        }
    }

    match res {
        Ok((bytes_tx, grpc_status)) => PipeOutcome::grpc(
            grpc_status,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            velda_core::InternalStatus::Completed,
        ),
        Err(_) => PipeOutcome::grpc(
            velda_grpc::GrpcStatus::Unavailable,
            bytes_rx,
            0,
            upstream_addr,
            velda_core::InternalStatus::UpstreamError,
        ),
    }
}

async fn pipe_buffered_udp(
    client: &GrpcUdpClient,
    req: &L7Request,
    config: &GrpcConfig,
) -> Result<L7Response, GrpcOutcome> {
    let timeout = Duration::from_millis(config.max_call_duration_ms);

    let workflow = async {
        let b = req.body.as_slice();
        if !b.is_empty() {
            if b.len() >= 5 {
                let declared_len = u32::from_be_bytes([b[1], b[2], b[3], b[4]]) as usize;
                if declared_len > config.max_message_size {
                    return Err(GrpcOutcome::PayloadTooLarge(declared_len));
                }
            }
            if b.len() > config.max_message_size + 5 {
                return Err(GrpcOutcome::PayloadTooLarge(b.len()));
            }
        }

        let resp = client.send_request(req.clone()).await?;

        let b = resp.body.as_slice();
        if !b.is_empty() {
            if b.len() >= 5 {
                let declared_len = u32::from_be_bytes([b[1], b[2], b[3], b[4]]) as usize;
                if declared_len > config.max_message_size {
                    return Err(GrpcOutcome::PayloadTooLarge(declared_len));
                }
            }
            if b.len() > config.max_message_size + 5 {
                return Err(GrpcOutcome::PayloadTooLarge(b.len()));
            }
        }

        Ok(resp)
    };

    tokio::time::timeout(timeout, workflow)
        .await
        .map_err(|_| GrpcOutcome::Timeout)?
}

pub(crate) async fn serve_udp(
    mut server_stream: GrpcServerStream,
    upstream: &Arc<GrpcUdpUpstream>,
    config: &GrpcConfig,
) -> PipeOutcome {
    let req_data = match server_stream
        .read_raw_message(config.max_message_size)
        .await
    {
        Ok(data) => data,
        Err(_) => {
            let _ = server_stream.respond.send_trailers_only(
                GrpcStatus::ResourceExhausted,
                Some("request message size exceeds limit"),
            );
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::ResourceExhausted,
                0,
                0,
                None,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };
    let bytes_rx = req_data.len() as u64;

    let l7_req = L7Request::new(
        server_stream.head.method.clone(),
        server_stream.head.uri.clone(),
        http::Version::HTTP_3,
        server_stream.head.headers.clone(),
        Body::Bytes(req_data),
    );

    let client = match upstream.acquire(config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream gRPC over UDP connection"
            );
            let _ = server_stream
                .respond
                .send_trailers_only(GrpcStatus::Unavailable, Some("upstream unavailable"));
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::Unavailable,
                bytes_rx,
                0,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(client.target());

    let mut pipe_res = pipe_buffered_udp(&client, &l7_req, config).await;

    if let Err(ref e) = pipe_res
        && e.is_stale_or_refused()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            error = %e,
            "gRPC UDP connection dropped; self-healing with fresh connection"
        );
        if let Ok(fresh_client) = upstream.acquire_fresh(config).await {
            upstream_addr = Some(fresh_client.target());
            pipe_res = pipe_buffered_udp(&fresh_client, &l7_req, config).await;
        }
    }

    match pipe_res {
        Ok(resp) => {
            let status = resp
                .headers
                .get(velda_grpc::wire::GrpcWire::STATUS_NAME)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok())
                .map(GrpcStatus::from_code)
                .unwrap_or(GrpcStatus::Ok);

            let bytes_tx = resp.body.len() as u64;
            let body_bytes = if resp.body.is_empty() {
                None
            } else {
                Some(resp.body.to_bytes())
            };

            let _ = server_stream
                .respond
                .send_unary_response(status, body_bytes.as_deref(), Some(resp.headers))
                .await;
            PipeOutcome::grpc(
                velda_grpc::GrpcStatus::from_u8(status as u8),
                bytes_rx,
                bytes_tx,
                upstream_addr,
                velda_core::InternalStatus::Completed,
            )
        }
        Err(_) => {
            let _ = server_stream
                .respond
                .send_trailers_only(GrpcStatus::Unavailable, Some("upstream bridge failure"));
            PipeOutcome::grpc(
                velda_grpc::GrpcStatus::Unavailable,
                bytes_rx,
                0,
                upstream_addr,
                velda_core::InternalStatus::UpstreamError,
            )
        }
    }
}

async fn pipe_buffered_rdma(
    head: &Http2ServerRequestHead,
    req_data: &Bytes,
    respond: &mut GrpcResponder,
    connector: &mut GrpcUpstreamConnector,
    config: &GrpcConfig,
) -> Result<(u64, velda_grpc::GrpcStatus), GrpcOutcome> {
    let timeout = Duration::from_millis(config.max_call_duration_ms);

    let workflow = async {
        let has_body = !req_data.is_empty();
        let (upstream_resp_fut, mut upstream_send_stream) = connector
            .open_stream(
                head.method.clone(),
                head.uri.clone(),
                head.headers.clone(),
                !has_body,
            )
            .await?;

        if has_body {
            upstream_send_stream
                .send_chunk(req_data.clone(), true)
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        let mut response = upstream_resp_fut.await.map_err(GrpcOutcome::from_http2)?;

        let mut grpc_status = response
            .headers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u8>().ok())
            .map(velda_grpc::GrpcStatus::from_u8)
            .unwrap_or(velda_grpc::GrpcStatus::Ok);

        let is_end_of_stream = response.body.is_end_stream();
        let Some(mut downstream_send_stream) =
            respond.send_response_headers(response.status, &response.headers, is_end_of_stream)?
        else {
            return Ok((0, grpc_status));
        };

        let mut resp_len = 0;

        let mut has_trailers = false;
        let mut checked_resp_lpm = false;
        let mut resp_head = BytesMut::new();

        while let Some(chunk) = response
            .body
            .recv_chunk()
            .await
            .map_err(GrpcOutcome::from_http2)?
        {
            let len = chunk.len();
            resp_len += len;

            if !checked_resp_lpm {
                resp_head.extend_from_slice(&chunk);
                if resp_head.len() >= 5 {
                    let declared_len = u32::from_be_bytes([
                        resp_head[1],
                        resp_head[2],
                        resp_head[3],
                        resp_head[4],
                    ]) as usize;
                    if declared_len > config.max_message_size {
                        return Err(GrpcOutcome::PayloadTooLarge(declared_len));
                    }
                    checked_resp_lpm = true;
                }
            }

            if resp_len > config.max_message_size + 5 {
                return Err(GrpcOutcome::PayloadTooLarge(resp_len));
            }

            downstream_send_stream
                .send_chunk(chunk)
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        if let Some(trailers) = response
            .body
            .trailers()
            .await
            .map_err(GrpcOutcome::from_http2)?
        {
            if let Some(code) = trailers
                .get("grpc-status")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u8>().ok())
                .map(velda_grpc::GrpcStatus::from_u8)
            {
                grpc_status = code;
            }
            downstream_send_stream
                .send_trailers(trailers)
                .map_err(GrpcOutcome::from_http2)?;
            has_trailers = true;
        }

        if !has_trailers {
            downstream_send_stream
                .finish()
                .map_err(GrpcOutcome::from_http2)?;
        }

        Ok((resp_len as u64, grpc_status))
    };

    match tokio::time::timeout(timeout, workflow).await {
        Ok(res) => res,
        Err(_) => {
            let _ = respond.send_trailers_only(
                GrpcStatus::DeadlineExceeded,
                Some("gRPC call duration deadline exceeded"),
            );
            Err(GrpcOutcome::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "gRPC RDMA call timed out",
            )))
        }
    }
}

pub(crate) async fn serve_rdma(
    mut server_stream: GrpcServerStream,
    upstream: &Arc<GrpcRdmaUpstream>,
    config: &GrpcConfig,
) -> PipeOutcome {
    let req_data = match server_stream
        .read_raw_message(config.max_message_size)
        .await
    {
        Ok(data) => data,
        Err(_) => {
            let _ = server_stream.respond.send_trailers_only(
                GrpcStatus::ResourceExhausted,
                Some("request message too large"),
            );
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::ResourceExhausted,
                0,
                0,
                None,
                velda_core::InternalStatus::BadRequest,
            );
        }
    };
    let bytes_rx = req_data.len() as u64;

    let mut client = match upstream.acquire(config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream gRPC over RDMA connection"
            );
            let _ = server_stream
                .respond
                .send_trailers_only(GrpcStatus::Unavailable, Some("rdma upstream unavailable"));
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::Unavailable,
                bytes_rx,
                0,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let mut upstream_addr = client.target();

    let mut res = pipe_buffered_rdma(
        &server_stream.head,
        &req_data,
        &mut server_stream.respond,
        &mut client,
        config,
    )
    .await;

    if let Err(ref e) = res
        && e.is_stale_or_refused()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            error = %e,
            "gRPC RDMA upstream connection dropped or refused; self-healing with fresh connection"
        );
        if let Ok(mut fresh_client) = upstream.acquire_fresh(config).await {
            upstream_addr = fresh_client.target();
            res = pipe_buffered_rdma(
                &server_stream.head,
                &req_data,
                &mut server_stream.respond,
                &mut fresh_client,
                config,
            )
            .await;
        }
    }

    match res {
        Ok((bytes_tx, grpc_status)) => PipeOutcome::grpc(
            grpc_status,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            velda_core::InternalStatus::Completed,
        ),
        Err(_) => PipeOutcome::grpc(
            velda_grpc::GrpcStatus::Unavailable,
            bytes_rx,
            0,
            upstream_addr,
            velda_core::InternalStatus::UpstreamError,
        ),
    }
}
