use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use velda_grpc::GrpcStatus;
use velda_grpc::config::GrpcConfig;
use velda_grpc::outcome::GrpcOutcome;
use velda_grpc::tcp::server::stream::GrpcServerStream;

use crate::pipeline::PipeOutcome;
use crate::upstream::grpc::GrpcRdmaUpstream;

pub(crate) async fn serve(
    server_stream: GrpcServerStream,
    upstream: &Arc<GrpcRdmaUpstream>,
    config: &GrpcConfig,
) -> PipeOutcome {
    let GrpcServerStream {
        head,
        mut receiver,
        mut respond,
    } = server_stream;

    let client = match upstream.acquire(config).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream gRPC over RDMA connection"
            );
            let _ = respond
                .send_trailers_only(GrpcStatus::Unavailable, Some("rdma upstream unavailable"));
            return PipeOutcome::grpc(
                velda_grpc::GrpcStatus::Unavailable,
                0,
                0,
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let upstream_addr = client.target();

    let timeout = Duration::from_millis(config.max_call_duration_ms);

    let workflow = async {
        let (upstream_resp_fut, mut upstream_send_stream) = client
            .open_stream(head.method, head.uri, head.headers, false)
            .await?;

        let upstream_forward = async {
            let mut bytes_rx: u64 = 0;
            if !receiver.is_end_stream() {
                while let Some(data) = receiver
                    .recv_chunk()
                    .await
                    .map_err(GrpcOutcome::from_http2)?
                {
                    bytes_rx += data.len() as u64;
                    upstream_send_stream
                        .send_chunk(data, false)
                        .await
                        .map_err(GrpcOutcome::from_http2)?;
                }
                if let Some(trailers) = receiver.take_trailers() {
                    upstream_send_stream
                        .send_trailers(trailers)
                        .map_err(GrpcOutcome::from_http2)?;
                } else {
                    upstream_send_stream
                        .send_chunk(Bytes::new(), true)
                        .await
                        .map_err(GrpcOutcome::from_http2)?;
                }
            } else {
                upstream_send_stream
                    .send_chunk(Bytes::new(), true)
                    .await
                    .map_err(GrpcOutcome::from_http2)?;
            }
            Ok::<u64, GrpcOutcome>(bytes_rx)
        };

        let downstream_forward = async {
            let mut response = upstream_resp_fut.await.map_err(GrpcOutcome::from_http2)?;

            let mut grpc_status = response
                .headers
                .get("grpc-status")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u8>().ok())
                .map(velda_grpc::GrpcStatus::from_u8)
                .unwrap_or(velda_grpc::GrpcStatus::Ok);

            let is_end_of_stream = response.body.is_end_stream();
            let Some(mut downstream_send_stream) = respond.send_response_headers(
                response.status,
                &response.headers,
                is_end_of_stream,
            )?
            else {
                return Ok((0, grpc_status));
            };

            let mut bytes_tx: u64 = 0;
            let mut has_trailers = false;

            while let Some(data) = response
                .body
                .recv_chunk()
                .await
                .map_err(GrpcOutcome::from_http2)?
            {
                bytes_tx += data.len() as u64;
                downstream_send_stream
                    .send_chunk(data)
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

            Ok::<(u64, velda_grpc::GrpcStatus), GrpcOutcome>((bytes_tx, grpc_status))
        };

        let (bytes_rx, (bytes_tx, grpc_status)) =
            tokio::try_join!(upstream_forward, downstream_forward)?;
        Ok::<_, GrpcOutcome>((bytes_rx, bytes_tx, grpc_status))
    };

    match tokio::time::timeout(timeout, workflow).await {
        Ok(Ok((rx, tx, status))) => PipeOutcome::grpc(
            status,
            rx,
            tx,
            upstream_addr,
            velda_core::InternalStatus::Completed,
        ),
        Ok(Err(_)) => PipeOutcome::grpc(
            velda_grpc::GrpcStatus::Unavailable,
            0,
            0,
            upstream_addr,
            velda_core::InternalStatus::UpstreamError,
        ),
        Err(_) => {
            let _ = respond.send_trailers_only(
                GrpcStatus::DeadlineExceeded,
                Some("gRPC call duration deadline exceeded"),
            );
            PipeOutcome::grpc(
                velda_grpc::GrpcStatus::DeadlineExceeded,
                0,
                0,
                upstream_addr,
                velda_core::InternalStatus::UpstreamTimeout,
            )
        }
    }
}
