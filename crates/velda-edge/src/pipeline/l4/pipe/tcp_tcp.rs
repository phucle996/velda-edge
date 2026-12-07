use crate::runtime::pipeline::L4TcpConfig;
use crate::upstream::raw::TcpUpstream;
use std::sync::Arc;
use velda_sock::Connection;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve(
    conn: Connection,
    upstream: &Arc<TcpUpstream>,
    config: &L4TcpConfig,
    route_id: u16,
    upstream_id: u16,
    peer_ip: u128,
    peer_port_be: u16,
    listener_id: &str,
) {
    tracing::debug!(
        listener = %listener_id,
        route = %route_id,
        upstream = %upstream_id,
        peer_ip = %peer_ip,
        peer_port = u16::from_be(peer_port_be),
        "Proxying L4 TCP stream to upstream backend via forward_connection (Zero TLS)"
    );

    let idle_timeout = config.idle_timeout.or(Some(upstream.timeouts().idle));
    let buffer_size = config.copy_buffer_size;

    let ingress_nanos = velda_core::clock::now_unix_nanos();
    let (request_id, _) = velda_core::request_id::next_request_id(ingress_nanos);

    let result = upstream
        .dispatch_stream(|stream| async move {
            let upstream_addr = stream.peer_addr().ok();
            let res = velda_sock::forward_connection(conn, stream, buffer_size, idle_timeout).await;
            Ok::<_, std::convert::Infallible>((res, upstream_addr))
        })
        .await;

    let (rx, tx, upstream_ip, upstream_port, completion, forward_err) = match result {
        Ok((Ok(stats), upstream_addr)) => {
            let (up_ip, up_port) = upstream_addr
                .map(|a| {
                    (
                        velda_observability::encode_upstream_ip_u32(a.ip()),
                        a.port(),
                    )
                })
                .unwrap_or((0, 0));
            (
                stats.client_to_server_bytes,
                stats.server_to_client_bytes,
                up_ip,
                up_port,
                velda_core::InternalStatus::Completed,
                None,
            )
        }
        Ok((Err(e), upstream_addr)) => {
            let (up_ip, up_port) = upstream_addr
                .map(|a| {
                    (
                        velda_observability::encode_upstream_ip_u32(a.ip()),
                        a.port(),
                    )
                })
                .unwrap_or((0, 0));
            (
                0,
                0,
                up_ip,
                up_port,
                velda_core::InternalStatus::UpstreamError,
                Some(e.to_string()),
            )
        }
        Err(e) => (
            0,
            0,
            0,
            0,
            velda_core::InternalStatus::UpstreamError,
            Some(e.to_string()),
        ),
    };
    velda_observability::global_telemetry_store().emit(&velda_observability::TelemetryRecord {
        request_id: velda_core::request_id::entropy(request_id),
        ingress_time_nanos: ingress_nanos,
        duration_ns: velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos),
        peer_ip,
        bytes_rx: rx.min(u32::MAX as u64) as u32,
        bytes_tx: tx.min(u32::MAX as u64) as u32,
        upstream_ip,
        upstream_port,
        status_code: 0,
        route_id,
        upstream_id,
        ua_major_version: 0,
        rpc_msgs_or_flags: 0,
        pipe: velda_core::PipeKind::TcpTcp,
        internal_status: completion,
        method: velda_core::HttpMethod::Unknown,
        _reserved: 0,
        ua_family: velda_core::UaFamily::None,
        ua_os: velda_core::UaOs::Unknown,
        url_len: 0,
        url_bytes: [0; 184],
    });

    match forward_err {
        None => {
            tracing::debug!(
                upstream = %upstream_id,
                peer_ip = %peer_ip,
                peer_port = u16::from_be(peer_port_be),
                client_to_server = rx,
                server_to_client = tx,
                "L4 TCP stream forwarding completed"
            );
        }
        Some(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream_id,
                peer_ip = %peer_ip,
                peer_port = u16::from_be(peer_port_be),
                "L4 TCP stream forwarding terminated with error"
            );
        }
    }
}
