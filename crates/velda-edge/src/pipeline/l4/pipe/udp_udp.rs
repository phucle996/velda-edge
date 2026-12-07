use super::super::udp::SessionAcquisition;
use super::super::udp::UdpSessionKey;
use super::super::udp::get_udp_session_table;
use crate::runtime::pipeline::L4UdpConfig;
use crate::upstream::raw::UdpUpstream;
use std::sync::Arc;
use std::time::Duration;
use velda_router::UdpRoute;
use velda_sock::UdpSocket;

const GRO_SCRATCH_SIZE: usize = 65536;
const MAX_SENDMMSG_BATCH: usize = 32;
const DEFAULT_UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const WATCHDOG_INTERVAL: Duration = Duration::from_millis(500);
const WATCHDOG_TICK_STEP: Duration = Duration::from_millis(500);

thread_local! {
    static GRO_SCRATCH: std::cell::RefCell<Box<[u8; GRO_SCRATCH_SIZE]>> =
        std::cell::RefCell::new(vec![0u8; GRO_SCRATCH_SIZE].into_boxed_slice().try_into().unwrap());
}

fn try_recv_gro(
    socket: &tokio::net::UdpSocket,
    buf: &mut [u8],
) -> std::io::Result<Option<(usize, Option<u16>)>> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let fd = socket.as_raw_fd();

        socket
            .try_io(tokio::io::Interest::READABLE, || {
                let mut iov = libc::iovec {
                    iov_base: buf.as_mut_ptr() as *mut libc::c_void,
                    iov_len: buf.len(),
                };
                let mut cmsg_buf = [0u8; 128];
                // SAFETY: msghdr is a plain C struct where zero-initialization is valid.
                let mut msg = unsafe { std::mem::zeroed::<libc::msghdr>() };
                msg.msg_iov = &mut iov;
                msg.msg_iovlen = 1;
                msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
                msg.msg_controllen = cmsg_buf.len() as _;

                // SAFETY: fd is a live UDP socket fd; msg references live stack iov and cmsg_buf.
                let ret = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_DONTWAIT) };
                if ret < 0 {
                    return Err(std::io::Error::last_os_error());
                }

                if msg.msg_flags & libc::MSG_TRUNC != 0 {
                    return Ok((0, None));
                }

                let bytes_read = ret as usize;
                let mut gso_size: Option<u16> = None;

                const UDP_GRO: libc::c_int = 104;
                // SAFETY: msg was populated by recvmsg with a valid msg_control buffer.
                let mut cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
                while !cmsg.is_null() {
                    // SAFETY: cmsg is non-null and within msg_control; UDP_GRO carries a u16 segment size.
                    unsafe {
                        if (*cmsg).cmsg_level == libc::IPPROTO_UDP && (*cmsg).cmsg_type == UDP_GRO {
                            let data_ptr = libc::CMSG_DATA(cmsg) as *const u16;
                            let val = std::ptr::read_unaligned(data_ptr);
                            if val > 0 {
                                gso_size = Some(val);
                            }
                            break;
                        }
                        cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
                    }
                }

                Ok((bytes_read, gso_size))
            })
            .map(Some)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::WouldBlock {
                    Ok(None)
                } else {
                    Err(e)
                }
            })
    }
    #[cfg(not(target_os = "linux"))]
    {
        match socket.try_recv(buf) {
            Ok(n) => Ok(Some((n, None))),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

async fn send_batch_to_socket(socket: &tokio::net::UdpSocket, batch: &[bytes::Bytes]) {
    if batch.is_empty() {
        return;
    }
    if batch.len() == 1 {
        let _ = socket.send(&batch[0]).await;
        return;
    }

    #[cfg(target_os = "linux")]
    let sent = {
        use std::os::fd::AsRawFd;
        let fd = socket.as_raw_fd();
        let batch_len = batch.len().min(MAX_SENDMMSG_BATCH);

        let mut iovecs = [libc::iovec {
            iov_base: std::ptr::null_mut(),
            iov_len: 0,
        }; MAX_SENDMMSG_BATCH];
        // SAFETY: mmsghdr is a plain C struct where zero-initialization is valid.
        let mut msgs = unsafe { std::mem::zeroed::<[libc::mmsghdr; MAX_SENDMMSG_BATCH]>() };

        for i in 0..batch_len {
            iovecs[i].iov_base = batch[i].as_ptr() as *mut libc::c_void;
            iovecs[i].iov_len = batch[i].len();
            msgs[i].msg_hdr.msg_iov = &mut iovecs[i];
            msgs[i].msg_hdr.msg_iovlen = 1;
        }

        // SAFETY: fd is a live UDP socket fd; msgs[..batch_len] point to live iovecs into batch.
        let ret =
            unsafe { libc::sendmmsg(fd, msgs.as_mut_ptr(), batch_len as u32, libc::MSG_DONTWAIT) };
        if ret > 0 { ret as usize } else { 0 }
    };

    #[cfg(target_os = "linux")]
    {
        let batch_len = batch.len().min(MAX_SENDMMSG_BATCH);
        for data in &batch[sent..batch_len] {
            if let Err(e) = socket.send(data).await {
                tracing::warn!(error = %e, "Failed forwarding UDP datagram to upstream");
                break;
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        for data in batch {
            if let Err(e) = socket.send(data).await {
                tracing::warn!(error = %e, "Failed forwarding UDP datagram to upstream");
                break;
            }
        }
    }
}

pub(crate) async fn serve(
    downstream_socket: Arc<UdpSocket>,
    upstream: &Arc<UdpUpstream>,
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
    let selection_ctx = match token {
        Some(tok) => velda_lb::SelectionContext::with_hash(tok),
        None => velda_lb::SelectionContext::with_client_ip(client_ip),
    };

    let Some(target_addr) = upstream.select_target_with_context(&selection_ctx) else {
        tracing::error!(
            listener = %key.listener_id,
            route = %route_id,
            upstream = %upstream_id,
            peer = %client_addr,
            "No backend endpoints available for L4 UDP upstream; dropping datagram"
        );
        return;
    };

    if is_unidirectional {
        tracing::debug!(
            listener = %key.listener_id,
            target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
            peer = %client_addr,
            "Forwarding UDP datagram unidirectionally"
        );
        let ingress_nanos = velda_core::clock::now_unix_nanos();
        let (request_id, _) = velda_core::request_id::next_request_id(ingress_nanos);
        let (target_ip, target_port_be) = target_addr;
        let completion = match downstream_socket
            .send_to(&initial_bytes, target_ip, target_port_be)
            .await
        {
            Ok(_) => velda_core::InternalStatus::Completed,
            Err(e) => {
                tracing::trace!(
                    error = %e,
                    listener = %key.listener_id,
                    target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
                    peer = %client_addr,
                    "Failed to forward UDP datagram (unidirectional)"
                );
                velda_core::InternalStatus::UpstreamError
            }
        };
        velda_observability::global_telemetry_store().emit(&velda_observability::TelemetryRecord {
            request_id: velda_core::request_id::entropy(request_id),
            ingress_time_nanos: ingress_nanos,
            duration_ns: velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos),
            peer_ip: client_ip,
            bytes_rx: initial_bytes.len().min(u32::MAX as usize) as u32,
            bytes_tx: 0,
            upstream_ip: if velda_core::lut::ip::is_v4_u128(target_addr.0) {
                (target_addr.0 & 0xFFFF_FFFF) as u32
            } else {
                0
            },
            upstream_port: u16::from_be(target_addr.1),
            status_code: 0,
            route_id,
            upstream_id,
            ua_major_version: 0,
            rpc_msgs_or_flags: 0,
            pipe: velda_core::PipeKind::UdpUdp,
            internal_status: completion,
            method: velda_core::HttpMethod::Unknown,
            _reserved: 0,
            ua_family: velda_core::UaFamily::None,
            ua_os: velda_core::UaOs::Unknown,
            url_len: 0,
            url_bytes: [0; 184],
        });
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

    tracing::debug!(
        listener = %session_key.listener_id,
        target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
        client = %client_addr,
        token = ?token,
        "Established new bidirectional L4 UDP session"
    );

    let up_clone = Arc::clone(upstream);
    let unassured_timeout = config.unassured_timeout;
    let idle_timeout = udp_idle_timeout.unwrap_or(DEFAULT_UDP_IDLE_TIMEOUT);

    tokio::spawn(async move {
        let ingress_nanos = velda_core::clock::now_unix_nanos();
        let (request_id, _) = velda_core::request_id::next_request_id(ingress_nanos);
        let emit_telemetry =
            |peer_ip: u128, rx: u64, tx: u64, completion: velda_core::InternalStatus| {
                velda_observability::global_telemetry_store().emit(
                    &velda_observability::TelemetryRecord {
                        request_id: velda_core::request_id::entropy(request_id),
                        ingress_time_nanos: ingress_nanos,
                        duration_ns: velda_core::clock::now_unix_nanos()
                            .saturating_sub(ingress_nanos),
                        peer_ip,
                        bytes_rx: rx.min(u32::MAX as u64) as u32,
                        bytes_tx: tx.min(u32::MAX as u64) as u32,
                        upstream_ip: if velda_core::lut::ip::is_v4_u128(target_addr.0) {
                            (target_addr.0 & 0xFFFF_FFFF) as u32
                        } else {
                            0
                        },
                        upstream_port: u16::from_be(target_addr.1),
                        status_code: 0,
                        route_id,
                        upstream_id,
                        ua_major_version: 0,
                        rpc_msgs_or_flags: 0,
                        pipe: velda_core::PipeKind::UdpUdp,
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
        let upstream_socket = match up_clone.connect_socket(target_addr.0, target_addr.1) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    listener = %session_key.listener_id,
                    target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
                    "Failed to connect accelerated upstream UDP socket for L4 session"
                );
                get_udp_session_table().remove(&session_key);
                emit_telemetry(client_ip, 0, 0, velda_core::InternalStatus::UpstreamError);
                return;
            }
        };

        let mut bytes_rx = initial_bytes.len() as u64;
        let mut bytes_tx = 0u64;
        if let Err(e) = upstream_socket.send(&initial_bytes).await {
            tracing::warn!(
                error = %e,
                listener = %session_key.listener_id,
                target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
                "Failed to send initial UDP datagram to upstream"
            );
            get_udp_session_table().remove(&session_key);
            emit_telemetry(client_ip, 0, 0, velda_core::InternalStatus::UpstreamError);
            return;
        }

        let mut has_activity = false;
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
                            let mut batch: [bytes::Bytes; MAX_SENDMMSG_BATCH] = Default::default();
                            batch[0] = first_data;
                            let mut batch_count = 1;
                            while batch_count < MAX_SENDMMSG_BATCH {
                                match rx.try_recv() {
                                    Ok(d) => {
                                        batch[batch_count] = d;
                                        batch_count += 1;
                                    }
                                    Err(_) => break,
                                }
                            }

                            for pkt in &batch[..batch_count] {
                                bytes_rx += pkt.len() as u64;
                            }
                            send_batch_to_socket(&upstream_socket, &batch[..batch_count]).await;
                            has_activity = true;
                        }
                        None => break,
                    }
                }
                ready_res = upstream_socket.readable() => {
                    if ready_res.is_err() {
                        break;
                    }

                    let mut drained_any = false;
                    let mut fallback_packet: Option<(bytes::Bytes, Option<u16>)> = None;
                    let (peer_ip, peer_port_be) = *session_peer.read();
                    let current_peer = velda_sock::raw_to_socket_addr(peer_ip, peer_port_be);
                    GRO_SCRATCH.with(|cell| {
                        let mut buf = cell.borrow_mut();
                        while let Ok(Some((n, gso_size))) = try_recv_gro(&upstream_socket, &mut buf[..]) {
                            if n == 0 {
                                continue;
                            }
                            drained_any = true;
                            match downstream_socket.try_send_gso_aware(
                                &buf[..n],
                                gso_size,
                                peer_ip,
                                peer_port_be,
                            ) {
                                Some(Ok(_)) => {
                                    bytes_tx += n as u64;
                                }
                                Some(Err(e)) => {
                                    tracing::trace!(
                                        error = %e,
                                        client = %current_peer,
                                        "Failed forwarding UDP reply back to client"
                                    );
                                    break;
                                }
                                None => {
                                    fallback_packet = Some((bytes::Bytes::copy_from_slice(&buf[..n]), gso_size));
                                    break;
                                }
                            }
                        }
                    });

                    if let Some((pkt, gso_size)) = fallback_packet {
                        let pkt_len = pkt.len() as u64;
                        if let Err(e) = downstream_socket
                            .send_gso_aware(&pkt, gso_size, peer_ip, peer_port_be)
                            .await
                        {
                            tracing::trace!(
                                error = %e,
                                client = %current_peer,
                                "Failed forwarding UDP reply back to client with backpressure"
                            );
                            break;
                        }
                        bytes_tx += pkt_len;
                    }

                    if drained_any {
                        assured = true;
                        has_activity = true;
                    }
                }
                _ = watchdog_interval.tick() => {
                    let active = std::mem::replace(&mut has_activity, false);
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
                            target_ip = format_args!("{:#x}", target_addr.0), target_port = u16::from_be(target_addr.1),
                            assured,
                            "UDP L4 session timeout elapsed ({limit:?}); closing session"
                        );
                        break;
                    }
                }
            }
        }

        let (final_peer_ip, _) = *session_peer.read();
        get_udp_session_table().remove(&session_key);
        emit_telemetry(
            final_peer_ip,
            bytes_rx,
            bytes_tx,
            velda_core::InternalStatus::Completed,
        );
    });
}
