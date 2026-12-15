use crate::runtime::pipeline::L4TcpConfig;
use crate::upstream::raw::TcpUpstream;
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::time::Duration;
use velda_sock::{Connection, TransferStats};

async fn wait_sockmap_closed(
    downstream: &tokio::net::TcpStream,
    upstream: &tokio::net::TcpStream,
    idle_timeout: Option<Duration>,
) {
    let check_closed_try_io = |stream: &tokio::net::TcpStream| -> bool {
        let fd = stream.as_raw_fd();
        match stream.try_io(tokio::io::Interest::READABLE, || {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN | libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR,
                revents: 0,
            };
            // SAFETY: Valid pollfd pointing to a live TCP socket fd.
            let pr = unsafe { libc::poll(&raw mut pfd, 1, 0) };
            if pr <= 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
            }
            if pfd.revents & (libc::POLLRDHUP | libc::POLLHUP | libc::POLLERR) != 0 {
                return Ok(true);
            }
            if pfd.revents & libc::POLLIN != 0 {
                let mut b = 0u8;
                // SAFETY: Nonblocking 1-byte peek on a live TCP socket fd.
                let n = unsafe {
                    libc::recv(
                        fd,
                        (&raw mut b).cast(),
                        1,
                        libc::MSG_PEEK | libc::MSG_DONTWAIT,
                    )
                };
                if n == 0 {
                    return Ok(true);
                }
                if n < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() != std::io::ErrorKind::WouldBlock {
                        return Ok(true);
                    }
                }
            }
            Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
        }) {
            Ok(closed) => closed,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => false,
            Err(_) => true,
        }
    };

    let timeout = idle_timeout.unwrap_or(Duration::from_secs(300));
    let deadline = tokio::time::Instant::now() + timeout;

    loop {
        if check_closed_try_io(downstream) || check_closed_try_io(upstream) {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return,
            r = downstream.readable() => {
                if r.is_err() || check_closed_try_io(downstream) {
                    return;
                }
            }
            r = upstream.readable() => {
                if r.is_err() || check_closed_try_io(upstream) {
                    return;
                }
            }
        }
    }
}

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
    let sockmap = velda_ingress::lookup_sockmap(velda_core::fnv1a_hash_32(listener_id));

    let ingress_nanos = velda_core::clock::now_unix_nanos();
    let (request_id, _) = velda_core::request_id::next_request_id(ingress_nanos);

    let result = upstream
        .dispatch_stream(|stream| async move {
            let upstream_addr = stream.peer_addr().ok();
            if let Some(ref map) = sockmap {
                match map.splice_pair(conn.stream.as_raw_fd(), stream.as_raw_fd()) {
                    Ok(guard) => {
                        wait_sockmap_closed(&conn.stream, &stream, idle_timeout).await;
                        drop(guard);
                        return Ok::<_, std::convert::Infallible>((
                            Ok(TransferStats {
                                client_to_server_bytes: 0,
                                server_to_client_bytes: 0,
                            }),
                            upstream_addr,
                        ));
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "BPF sockmap splice failed; falling back to userspace forward"
                        );
                    }
                }
            }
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
                velda_core::Reason::Ok,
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
                velda_core::Reason::UpstreamError,
                Some(e.to_string()),
            )
        }
        Err(e) => (
            0,
            0,
            0,
            0,
            velda_core::Reason::UpstreamError,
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
        reason: completion,
        method: velda_core::HttpMethod::Unknown,
        record_kind: 0,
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
