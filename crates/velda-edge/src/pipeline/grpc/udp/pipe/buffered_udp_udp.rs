use std::sync::Arc;
use std::time::Duration;

use velda_core::{L7Request, L7Response};
use velda_grpc::config::GrpcConfig;
use velda_grpc::outcome::GrpcOutcome;
use velda_grpc::udp::client::connector::GrpcUdpClient;

use crate::upstream::GrpcUdpUpstream;

async fn pipe_buffered_wire(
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

pub async fn serve(
    req: &L7Request,
    upstream: &Arc<GrpcUdpUpstream>,
    config: &GrpcConfig,
) -> Result<(L7Response, Option<(u128, u16)>), GrpcOutcome> {
    let client = upstream.acquire(config).await.map_err(|e| {
        tracing::warn!(
            error = %e,
            upstream = %upstream.id(),
            "Failed to acquire upstream gRPC over UDP client"
        );
        GrpcOutcome::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            e.to_string(),
        ))
    })?;
    let mut upstream_addr = Some(client.target());

    let mut pipe_res = pipe_buffered_wire(&client, req, config).await;

    // If upstream QUIC connection dropped or reset, acquire a fresh client and retry once.
    if let Err(ref e) = pipe_res
        && e.is_stale_or_refused()
    {
        tracing::debug!(
            upstream = %upstream.id(),
            error = %e,
            "gRPC over UDP connection dropped; self-healing with fresh connection"
        );
        if let Ok(fresh_client) = upstream.acquire_fresh(config).await {
            upstream_addr = Some(fresh_client.target());
            pipe_res = pipe_buffered_wire(&fresh_client, req, config).await;
        }
    }

    pipe_res.map(|resp| (resp, upstream_addr))
}
