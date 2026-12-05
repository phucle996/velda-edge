use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use quinn_proto::{
    Connection, ConnectionHandle, Dir, Endpoint, EndpointConfig, Event, ServerConfig, StreamEvent,
    StreamId,
};
use velda_core::{Body, L7Request, L7Response};

use crate::GrpcStatus;
use crate::config::GrpcConfig;
use crate::outcome::GrpcOutcome;
use crate::udp::wire::{
    GrpcUdpForwardingAddrs, GrpcUdpIngressEnrich, UdpFrame, decode_qpack_ingress, decode_udp_frame,
    encode_qpack_response, encode_udp_frame, encode_varint,
};

#[derive(Debug, Clone)]
pub struct OutgoingDatagram {
    pub peer_ip: u128,
    pub peer_port_be: u16,
    pub payload: Bytes,
}

#[derive(Debug)]
pub struct GrpcUdpRequestEvent {
    pub handle: ConnectionHandle,
    pub stream_id: StreamId,
    pub request: L7Request,
}

#[derive(Default)]
struct StreamSlot {
    wire_buf: BytesMut,
    body_buf: Option<BytesMut>,
    request: Option<L7Request>,
}

pub struct GrpcUdpEngine {
    endpoint: Endpoint,
    connections: HashMap<ConnectionHandle, Connection>,
    connection_signals: HashMap<ConnectionHandle, (u64, u16)>,
    control_streams: HashSet<ConnectionHandle>,
    streams: HashMap<(ConnectionHandle, StreamId), StreamSlot>,
    config: GrpcConfig,
    transmit_buf: Vec<u8>,
}

impl std::fmt::Debug for GrpcUdpEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcUdpEngine")
            .field("connections", &self.connections.len())
            .field("active_streams", &self.streams.len())
            .finish()
    }
}

impl GrpcUdpEngine {
    pub fn new(server_config: Arc<ServerConfig>, config: GrpcConfig) -> Self {
        let endpoint_config = Arc::new(EndpointConfig::default());
        let endpoint = Endpoint::new(endpoint_config, Some(server_config), false, None);
        Self {
            endpoint,
            connections: HashMap::new(),
            connection_signals: HashMap::new(),
            control_streams: HashSet::new(),
            streams: HashMap::new(),
            config,
            transmit_buf: Vec::with_capacity(65535),
        }
    }

    pub fn handle_datagram(
        &mut self,
        now: Instant,
        remote_ip: u128,
        remote_port_be: u16,
        local_addr: Option<(u128, u16)>,
        data: &[u8],
    ) -> (Vec<OutgoingDatagram>, Vec<GrpcUdpRequestEvent>) {
        let remote = if velda_core::lut::ip::is_v4_u128(remote_ip) {
            std::net::SocketAddr::V4(velda_core::lut::ip::v4itoaddr(remote_ip, remote_port_be))
        } else {
            std::net::SocketAddr::V6(velda_core::lut::ip::v6itoaddr(remote_ip, remote_port_be))
        };
        let local_ip = local_addr.map(|(ip, _)| {
            if velda_core::lut::ip::is_v4_u128(ip) {
                std::net::IpAddr::V4(*velda_core::lut::ip::v4itoaddr(ip, 0).ip())
            } else {
                std::net::IpAddr::V6(*velda_core::lut::ip::v6itoaddr(ip, 0).ip())
            }
        });
        let forwarding = local_addr.map(|(lip, lport_be)| GrpcUdpForwardingAddrs {
            peer_ip: remote_ip,
            local_ip: lip,
            local_port_be: lport_be,
        });
        let mut outgoing = Vec::new();
        let mut ready_requests = Vec::new();

        let mut resp_buf = Vec::new();
        let bytes_mut = BytesMut::from(data);

        let event = self
            .endpoint
            .handle(now, remote, local_ip, None, bytes_mut, &mut resp_buf);

        if !resp_buf.is_empty() {
            outgoing.push(OutgoingDatagram {
                peer_ip: remote_ip,
                peer_port_be: remote_port_be,
                payload: Bytes::from(resp_buf),
            });
        }

        let mut active_handle = None;
        if let Some(event) = event {
            match event {
                quinn_proto::DatagramEvent::NewConnection(incoming) => {
                    let mut accept_resp = Vec::new();
                    if let Ok((handle, conn)) =
                        self.endpoint.accept(incoming, now, &mut accept_resp, None)
                    {
                        if !accept_resp.is_empty() {
                            outgoing.push(OutgoingDatagram {
                                peer_ip: remote_ip,
                                peer_port_be: remote_port_be,
                                payload: Bytes::from(accept_resp),
                            });
                        }
                        self.connections.insert(handle, conn);
                        active_handle = Some(handle);
                    }
                }
                quinn_proto::DatagramEvent::ConnectionEvent(handle, ev) => {
                    if let Some(conn) = self.connections.get_mut(&handle) {
                        conn.handle_event(ev);
                        active_handle = Some(handle);
                    }
                }
                quinn_proto::DatagramEvent::Response(_) => {}
            }
        }

        if let Some(handle) = active_handle {
            let mut is_lost = false;
            if let Some(conn) = self.connections.get_mut(&handle) {
                let (conn_ja4, conn_tls_traits) =
                    match self.connection_signals.get(&handle).copied() {
                        Some((j, t)) if j != 0 => (j, t),
                        _ => {
                            let (j, t) = velda_tls::extract_quic_signals(conn);
                            if j != 0 {
                                self.connection_signals.insert(handle, (j, t));
                            }
                            (j, t)
                        }
                    };
                if !conn.is_handshaking()
                    && !self.control_streams.contains(&handle)
                    && let Some(ctrl_stream_id) = conn.streams().open(Dir::Uni)
                {
                    let mut ctrl_buf = BytesMut::new();
                    encode_varint(0x00, &mut ctrl_buf);
                    let settings = vec![(0x01, 0), (0x06, 16384)];
                    encode_udp_frame(&UdpFrame::Settings(settings), &mut ctrl_buf);
                    let _ = conn.send_stream(ctrl_stream_id).write(&ctrl_buf);
                    self.control_streams.insert(handle);
                }

                self.transmit_buf.clear();
                while let Some(transmit) = conn.poll_transmit(now, 1, &mut self.transmit_buf) {
                    if transmit.size > 0 {
                        let packet = Bytes::copy_from_slice(&self.transmit_buf[..transmit.size]);
                        outgoing.push(OutgoingDatagram {
                            peer_ip: match transmit.destination.ip() {
                                std::net::IpAddr::V4(v4) => {
                                    velda_core::lut::ip::v4_to_u128(v4.to_bits())
                                }
                                std::net::IpAddr::V6(v6) => v6.to_bits(),
                            },
                            peer_port_be: transmit.destination.port().to_be(),
                            payload: packet,
                        });
                    }
                    self.transmit_buf.clear();
                }

                let ready_start = ready_requests.len();
                while let Some(event) = conn.poll() {
                    match event {
                        Event::Stream(StreamEvent::Opened { dir }) => {
                            while let Some(id) = conn.streams().accept(dir) {
                                if id.dir() == Dir::Bi {
                                    Self::process_readable_stream(
                                        handle,
                                        id,
                                        conn,
                                        &mut self.streams,
                                        &mut ready_requests,
                                        self.config.max_message_size,
                                        forwarding,
                                    );
                                }
                            }
                        }
                        Event::Stream(StreamEvent::Readable { id }) => {
                            if id.dir() == Dir::Uni {
                                if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
                                    while let Some(_chunk) = chunks.next(65535).ok().flatten() {}
                                }
                            } else {
                                Self::process_readable_stream(
                                    handle,
                                    id,
                                    conn,
                                    &mut self.streams,
                                    &mut ready_requests,
                                    self.config.max_message_size,
                                    forwarding,
                                );
                            }
                        }
                        Event::Stream(StreamEvent::Stopped { id, .. }) => {
                            self.streams.remove(&(handle, id));
                        }
                        Event::ConnectionLost { .. } => {
                            is_lost = true;
                        }
                        _ => {}
                    }
                }
                for req_ev in &mut ready_requests[ready_start..] {
                    req_ev.request.state.is_tls = true;
                    req_ev.request.state.ja4 = conn_ja4;
                    req_ev.request.state.tls_traits = conn_tls_traits;
                    let pseudo = req_ev.request.state.wire_traits();
                    req_ev.request.state.set_wire_traits(
                        (velda_core::bitfield::WIRE_PROTO_H3
                            << velda_core::bitfield::WIRE_PROTO_SHIFT)
                            | pseudo,
                    );
                }

                self.transmit_buf.clear();
                while let Some(transmit) = conn.poll_transmit(now, 1, &mut self.transmit_buf) {
                    if transmit.size > 0 {
                        let packet = Bytes::copy_from_slice(&self.transmit_buf[..transmit.size]);
                        outgoing.push(OutgoingDatagram {
                            peer_ip: match transmit.destination.ip() {
                                std::net::IpAddr::V4(v4) => {
                                    velda_core::lut::ip::v4_to_u128(v4.to_bits())
                                }
                                std::net::IpAddr::V6(v6) => v6.to_bits(),
                            },
                            peer_port_be: transmit.destination.port().to_be(),
                            payload: packet,
                        });
                    }
                    self.transmit_buf.clear();
                }
            }

            if is_lost {
                self.connections.remove(&handle);
                self.connection_signals.remove(&handle);
                self.control_streams.remove(&handle);
                self.streams.retain(|(h, _), _| *h != handle);
            }
        }

        (outgoing, ready_requests)
    }

    pub fn handle_timeouts(&mut self, now: Instant) -> Vec<OutgoingDatagram> {
        let mut outgoing = Vec::new();
        let mut closed_handles = Vec::new();

        for (&handle, conn) in self.connections.iter_mut() {
            if let Some(timeout) = conn.poll_timeout()
                && timeout <= now
            {
                conn.handle_timeout(now);

                self.transmit_buf.clear();
                while let Some(transmit) = conn.poll_transmit(now, 1, &mut self.transmit_buf) {
                    if transmit.size > 0 {
                        outgoing.push(OutgoingDatagram {
                            peer_ip: match transmit.destination.ip() {
                                std::net::IpAddr::V4(v4) => {
                                    velda_core::lut::ip::v4_to_u128(v4.to_bits())
                                }
                                std::net::IpAddr::V6(v6) => v6.to_bits(),
                            },
                            peer_port_be: transmit.destination.port().to_be(),
                            payload: Bytes::copy_from_slice(&self.transmit_buf[..transmit.size]),
                        });
                    }
                    self.transmit_buf.clear();
                }

                while let Some(event) = conn.poll() {
                    if matches!(event, Event::ConnectionLost { .. }) {
                        closed_handles.push(handle);
                    }
                }
            }
        }

        for handle in closed_handles {
            self.connections.remove(&handle);
            self.connection_signals.remove(&handle);
            self.control_streams.remove(&handle);
            self.streams.retain(|(h, _), _| *h != handle);
        }

        outgoing
    }

    fn process_readable_stream(
        handle: ConnectionHandle,
        id: StreamId,
        conn: &mut Connection,
        streams: &mut HashMap<(ConnectionHandle, StreamId), StreamSlot>,
        ready_requests: &mut Vec<GrpcUdpRequestEvent>,
        max_message_size: usize,
        forwarding: Option<GrpcUdpForwardingAddrs>,
    ) {
        let slot = streams.entry((handle, id)).or_default();
        let mut stream_finished = false;
        let mut payload_too_large = false;

        if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
            loop {
                match chunks.next(65535) {
                    Ok(Some(chunk)) => {
                        if slot.wire_buf.len() + chunk.bytes.len() > max_message_size + 65536 {
                            payload_too_large = true;
                            break;
                        }
                        slot.wire_buf.extend_from_slice(&chunk.bytes);
                    }
                    Ok(None) => {
                        stream_finished = true;
                        break;
                    }
                    Err(quinn_proto::ReadError::Blocked) => break,
                    Err(quinn_proto::ReadError::Reset(_)) => {
                        streams.remove(&(handle, id));
                        return;
                    }
                }
            }
            let _ = chunks.finalize();
        }

        if payload_too_large {
            let _ = conn
                .recv_stream(id)
                .stop(quinn_proto::VarInt::from_u32(0x0107));
            streams.remove(&(handle, id));
            return;
        }

        loop {
            match decode_udp_frame(&mut slot.wire_buf) {
                Ok(Some(frame)) => match frame {
                    UdpFrame::Headers(payload) => {
                        let ingress_nanos = velda_core::clock::now_unix_nanos();
                        let (_id, req_id) = velda_core::request_id::next_request_id(ingress_nanos);
                        match decode_qpack_ingress(
                            &payload,
                            GrpcUdpIngressEnrich {
                                request_id: req_id,
                                forwarding,
                            },
                        ) {
                            Ok(decoded) => {
                                let mut req = L7Request::new(
                                    decoded.method.unwrap_or(http::Method::POST),
                                    decoded.uri.unwrap_or_else(|| http::Uri::from_static("/")),
                                    http::Version::HTTP_3,
                                    decoded.headers,
                                    Body::Empty,
                                );
                                req.state.set_wire_traits(decoded.pseudo_order as u64);
                                slot.request = Some(req);
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "Failed to decode QPACK headers on gRPC UDP stream");
                                let _ = conn
                                    .recv_stream(id)
                                    .stop(quinn_proto::VarInt::from_u32(0x0106));
                                streams.remove(&(handle, id));
                                return;
                            }
                        }
                    }
                    UdpFrame::Data(payload) => {
                        if let Some(ref mut req) = slot.request {
                            match req.body {
                                Body::Empty => {
                                    if let Some(ref mut body_buf) = slot.body_buf {
                                        body_buf.extend_from_slice(&payload);
                                    } else {
                                        req.body = Body::Bytes(payload);
                                    }
                                }
                                Body::Bytes(ref existing) => {
                                    let mut body_buf = BytesMut::with_capacity(
                                        (existing.len() + payload.len())
                                            .max(8192)
                                            .next_power_of_two(),
                                    );
                                    body_buf.extend_from_slice(existing);
                                    body_buf.extend_from_slice(&payload);
                                    req.body = Body::Empty;
                                    slot.body_buf = Some(body_buf);
                                }
                                Body::Slab { .. } => {
                                    let mut body_buf = BytesMut::with_capacity(
                                        (req.body.len() + payload.len())
                                            .max(8192)
                                            .next_power_of_two(),
                                    );
                                    body_buf.extend_from_slice(req.body.as_slice());
                                    body_buf.extend_from_slice(&payload);
                                    req.body = Body::Empty;
                                    slot.body_buf = Some(body_buf);
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(error = %e, "Malformed frame on gRPC UDP stream");
                    let _ = conn
                        .recv_stream(id)
                        .stop(quinn_proto::VarInt::from_u32(0x0106));
                    streams.remove(&(handle, id));
                    return;
                }
            }
        }

        if stream_finished
            && let Some(mut slot) = streams.remove(&(handle, id))
            && let Some(mut request) = slot.request.take()
        {
            if let Some(buf) = slot.body_buf.take() {
                request.body = Body::Bytes(buf.freeze());
            }
            ready_requests.push(GrpcUdpRequestEvent {
                handle,
                stream_id: id,
                request,
            });
        }
    }

    pub fn send_response(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        stream_id: StreamId,
        response: &L7Response,
    ) -> Result<Vec<OutgoingDatagram>, GrpcOutcome> {
        let conn = self
            .connections
            .get_mut(&handle)
            .ok_or_else(|| GrpcOutcome::Internal("connection handle closed".into()))?;

        let mut header_payload = BytesMut::new();
        encode_qpack_response(response.status, &response.headers, &mut header_payload);
        let mut write_buf = BytesMut::new();
        encode_udp_frame(&UdpFrame::Headers(header_payload.freeze()), &mut write_buf);

        let b = response.body.as_slice();
        if !b.is_empty() {
            crate::udp::wire::encode_varint(0x00, &mut write_buf);
            crate::udp::wire::encode_varint(b.len() as u64, &mut write_buf);
            write_buf.extend_from_slice(b);
        }

        let mut written = 0;
        while written < write_buf.len() {
            match conn.send_stream(stream_id).write(&write_buf[written..]) {
                Ok(n) => {
                    if n == 0 {
                        break;
                    }
                    written += n;
                }
                Err(e) => return Err(GrpcOutcome::Internal(e.to_string())),
            }
        }

        let _ = conn.send_stream(stream_id).finish();

        let mut outgoing = Vec::new();
        self.transmit_buf.clear();
        while let Some(transmit) = conn.poll_transmit(now, 1, &mut self.transmit_buf) {
            if transmit.size > 0 {
                let packet = Bytes::copy_from_slice(&self.transmit_buf[..transmit.size]);
                outgoing.push(OutgoingDatagram {
                    peer_ip: match transmit.destination.ip() {
                        std::net::IpAddr::V4(v4) => velda_core::lut::ip::v4_to_u128(v4.to_bits()),
                        std::net::IpAddr::V6(v6) => v6.to_bits(),
                    },
                    peer_port_be: transmit.destination.port().to_be(),
                    payload: packet,
                });
            }
            self.transmit_buf.clear();
        }

        Ok(outgoing)
    }

    pub fn send_trailers_only(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        stream_id: StreamId,
        status: GrpcStatus,
        message: Option<&str>,
    ) -> Result<Vec<OutgoingDatagram>, GrpcOutcome> {
        let resp = status.to_l7_response(message);
        self.send_response(now, handle, stream_id, &resp)
    }

    #[inline]
    pub fn active_stream_count(&self) -> usize {
        self.streams.len()
    }
}
