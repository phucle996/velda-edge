use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_router::UdpRoute;
use velda_sock::UdpSocket;

use super::super::udp::{SessionAcquisition, UdpSessionKey, get_udp_session_table};
use crate::runtime::pipeline::L4UdpConfig;
use crate::upstream::rdma::RdmaUpstream;

pub const RDMA_RECV_POLL_TIMEOUT: Duration = Duration::from_millis(100);
pub const WATCHDOG_INTERVAL: Duration = Duration::from_millis(500);
pub const WATCHDOG_TICK_STEP: Duration = Duration::from_millis(500);
pub const MAX_OPPORTUNISTIC_DRAIN: usize = 31;
pub const DEFAULT_UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn serve(
    downstream_socket: Arc<UdpSocket>,
    upstream: &Arc<RdmaUpstream>,
    key: UdpSessionKey,
    initial_bytes: bytes::Bytes,
    route: &UdpRoute,
    config: &L4UdpConfig,
) {
    let client_ip = key.client_ip;
    let client_port_be = key.client_port_be;
    let client_addr = velda_sock::raw_to_socket_addr(client_ip, client_port_be);
    let token = key.token;
    let is_unidirectional = route.is_unidirectional();
    let udp_idle_timeout = route.udp_idle_timeout;
    let route_id = route.id;
    let upstream_id = route.upstream_id;
    tracing::debug!(
        listener = %key.listener_id,
        route = %route_id,
        upstream = %upstream_id,
        peer = %client_addr,
        token = ?token,
        is_unidirectional,
        "Proxying L4 UDP datagram to RDMA kernel-bypass upstream"
    );

    if is_unidirectional {
        let lease = match upstream.acquire().await {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    upstream = %upstream_id,
                    peer = %client_addr,
                    "Failed to acquire RDMA channel for unidirectional UDP forwarding"
                );
                return;
            }
        };

        let send_res = if let Ok(mut slab) = upstream.lease_slab_for_size(initial_bytes.len()) {
            slab[..initial_bytes.len()].copy_from_slice(&initial_bytes);
            lease.sender.send_lease(&slab, initial_bytes.len()).await
        } else {
            lease.sender.send(&initial_bytes).await
        };

        if let Err(e) = send_res {
            lease.mark_broken();
            tracing::warn!(
                error = %e,
                upstream = %upstream_id,
                peer = %client_addr,
                "Failed to send unidirectional UDP datagram over RDMA channel"
            );
        }
        return;
    }

    let session_table = get_udp_session_table();
    let (mut rx, initial_bytes) = match session_table.get_or_create(&key, config.max_sessions) {
        SessionAcquisition::Existing(sender) => {
            let _ = sender.try_send(initial_bytes);
            return;
        }
        SessionAcquisition::Created { sender: _, rx } => (rx, initial_bytes),
        SessionAcquisition::CapacityExceeded => {
            tracing::trace!(
                listener = %key.listener_id,
                peer = %client_addr,
                max = config.max_sessions,
                "L4 UDP session table capacity exceeded; dropping datagram"
            );
            return;
        }
    };

    let session_peer = session_table
        .get_peer(&key)
        .unwrap_or_else(|| Arc::new(parking_lot::RwLock::new((client_ip, client_port_be))));
    let session_key = key;

    let up_clone = Arc::clone(upstream);
    let unassured_timeout = config.unassured_timeout;
    let idle_timeout = udp_idle_timeout.unwrap_or(DEFAULT_UDP_IDLE_TIMEOUT);

    tokio::spawn(async move {
        let ingress_nanos = velda_core::clock::now_unix_nanos();
        let (request_id, _) = velda_core::request_id::next_request_id(ingress_nanos);
        let emit_telemetry = |peer_ip: u128,
                              upstream_addr: Option<(u128, u16)>,
                              rx: u64,
                              tx: u64,
                              completion: velda_core::InternalStatus| {
            let (upstream_ip, upstream_port) = upstream_addr
                .map(|a| {
                    (
                        if velda_core::lut::ip::is_v4_u128(a.0) {
                            (a.0 & 0xFFFF_FFFF) as u32
                        } else {
                            0
                        },
                        u16::from_be(a.1),
                    )
                })
                .unwrap_or((0, 0));
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns: velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos),
                    peer_ip,
                    bytes_rx: rx.min(u32::MAX as u64) as u32,
                    bytes_tx: tx.min(u32::MAX as u64) as u32,
                    upstream_ip,
                    upstream_port,
                    _cl0_pad: 0,
                    route_id,
                    upstream_id,
                    ua_major_version: 0,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::UdpRdma,
                    internal_status: completion,
                    method: velda_core::HttpMethod::Unknown,
                    _reserved: 0,
                    ua_family: velda_core::UaFamily::None,
                    ua_os: velda_core::UaOs::Unknown,
                    url_len: 0,
                    url_bytes: [0; 184],
                },
            );
        };
        let lease = match up_clone.acquire().await {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    listener = %session_key.listener_id,
                    upstream = %upstream_id,
                    "Failed to acquire RDMA lease for bidirectional L4 UDP session"
                );
                get_udp_session_table().remove(&session_key);
                emit_telemetry(
                    client_ip,
                    None,
                    0,
                    0,
                    velda_core::InternalStatus::UpstreamError,
                );
                return;
            }
        };
        let upstream_addr = lease.endpoint();

        let (rdma_sender, rdma_receiver) = lease.split();

        let send_res = if let Ok(mut slab) = up_clone.lease_slab_for_size(initial_bytes.len()) {
            slab[..initial_bytes.len()].copy_from_slice(&initial_bytes);
            rdma_sender.send_lease(&slab, initial_bytes.len()).await
        } else {
            rdma_sender.send(&initial_bytes).await
        };
        if let Err(e) = send_res {
            tracing::warn!(
                error = %e,
                listener = %session_key.listener_id,
                upstream = %upstream_id,
                "Failed to send initial UDP datagram over RDMA channel"
            );
            lease.mark_broken();
            get_udp_session_table().remove(&session_key);
            emit_telemetry(
                client_ip,
                Some(upstream_addr),
                0,
                0,
                velda_core::InternalStatus::UpstreamError,
            );
            return;
        }

        let mut bytes_rx = initial_bytes.len() as u64;
        let mut bytes_tx = 0u64;
        let mut completion = velda_core::InternalStatus::Completed;
        let has_activity = AtomicBool::new(false);
        let mut assured = false;
        let mut unassured_elapsed = Duration::ZERO;
        let mut idle_elapsed = Duration::ZERO;

        let mut watchdog_interval = tokio::time::interval(WATCHDOG_INTERVAL);
        watchdog_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                maybe_data = rx.recv() => {
                    match maybe_data {
                        Some(first_data) => {
                            let send_res = if let Ok(mut slab) = up_clone.lease_slab_for_size(first_data.len()) {
                                slab[..first_data.len()].copy_from_slice(&first_data);
                                rdma_sender.send_lease(&slab, first_data.len()).await
                            } else {
                                rdma_sender.send(&first_data).await
                            };
                            if let Err(e) = send_res {
                                tracing::warn!(
                                    error = %e,
                                    listener = %session_key.listener_id,
                                    upstream = %upstream_id,
                                    "Failed posting RDMA Send Work Request for client datagram"
                                );
                                completion = velda_core::InternalStatus::UpstreamError;
                                lease.mark_broken();
                                break;
                            }
                            bytes_rx += first_data.len() as u64;

                            let mut drained = 0;
                            while drained < MAX_OPPORTUNISTIC_DRAIN {
                                match rx.try_recv() {
                                    Ok(data) => {
                                        let send_res = if let Ok(mut slab) = up_clone.lease_slab_for_size(data.len()) {
                                            slab[..data.len()].copy_from_slice(&data);
                                            rdma_sender.send_lease(&slab, data.len()).await
                                        } else {
                                            rdma_sender.send(&data).await
                                        };
                                        if let Err(e) = send_res {
                                            tracing::warn!(
                                                error = %e,
                                                listener = %session_key.listener_id,
                                                upstream = %upstream_id,
                                                "Failed posting batched RDMA Send Work Request"
                                            );
                                            completion = velda_core::InternalStatus::UpstreamError;
                                            lease.mark_broken();
                                            break;
                                        }
                                        bytes_rx += data.len() as u64;
                                        drained += 1;
                                    }
                                    Err(_) => break,
                                }
                            }

                            has_activity.store(true, Ordering::Relaxed);
                        }
                        None => break,
                    }
                }
                rdma_res = rdma_receiver.recv(RDMA_RECV_POLL_TIMEOUT) => {
                    match rdma_res {
                        Ok(resp_payload) => {
                            let (peer_ip, peer_port_be) = *session_peer.read();
                            if let Err(e) = downstream_socket
                                .send_to(&resp_payload, peer_ip, peer_port_be)
                                .await
                            {
                                tracing::trace!(
                                    error = %e,
                                    client_ip = %peer_ip,
                                    client_port = u16::from_be(peer_port_be),
                                    "Failed forwarding RDMA reply back to UDP client"
                                );
                                break;
                            }
                            bytes_tx += resp_payload.len() as u64;
                            assured = true;
                            has_activity.store(true, Ordering::Relaxed);
                        }
                        Err(velda_rdma::RdmaError::Timeout(_)) => {
                        }
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                listener = %session_key.listener_id,
                                upstream = %upstream_id,
                                "RDMA channel receive failure during L4 UDP session"
                            );
                            completion = velda_core::InternalStatus::UpstreamError;
                            lease.mark_broken();
                            break;
                        }
                    }
                }
                _ = watchdog_interval.tick() => {
                    let active = has_activity.swap(false, Ordering::Relaxed);
                    if assured && active {
                        idle_elapsed = Duration::ZERO;
                        continue;
                    }

                    let (elapsed, limit) = match assured {
                        true => {
                            idle_elapsed += WATCHDOG_TICK_STEP;
                            (idle_elapsed, idle_timeout)
                        }
                        false => {
                            unassured_elapsed += WATCHDOG_TICK_STEP;
                            (unassured_elapsed, unassured_timeout)
                        }
                    };

                    if elapsed >= limit {
                        let (p_ip, p_port_be) = *session_peer.read();
                        tracing::debug!(
                            client_ip = %p_ip,
                            client_port = u16::from_be(p_port_be),
                            upstream = %upstream_id,
                            assured,
                            "L4 UDP-to-RDMA session timeout elapsed ({limit:?}); closing session"
                        );
                        break;
                    }
                }
            }
        }

        let (final_peer_ip, _) = *session_peer.read();
        lease.mark_broken();
        get_udp_session_table().remove(&session_key);
        emit_telemetry(
            final_peer_ip,
            Some(upstream_addr),
            bytes_rx,
            bytes_tx,
            completion,
        );
    });
}
