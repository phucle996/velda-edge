use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use http::StatusCode;
use quinn_proto::{
    Connection, ConnectionHandle, Dir, Endpoint, EndpointConfig, Event, ServerConfig, StreamEvent,
    StreamId,
};
use velda_core::{Body, L7Request, L7Response};

use crate::config::Http3Config;
use crate::outcome::Http3Outcome;
use crate::proto::frame::{
    Http3Frame, decode_frame, encode_frame, encode_varint, error_code, settings_id, stream_type,
};
use crate::proto::qpack::{H3ForwardingAddrs, H3IngressEnrich, decode_qpack_ingress_with_limit};

#[derive(Debug, Clone)]
pub struct OutgoingDatagram {
    pub peer_ip: u128,
    pub peer_port_be: u16,
    pub payload: Bytes,
    pub segment_size: Option<u16>,
}

#[derive(Debug)]
pub struct Http3RequestEvent {
    pub handle: ConnectionHandle,
    pub stream_id: StreamId,
    pub request: L7Request,
    pub is_early_data: bool,
}

#[derive(Default)]
struct StreamSlot {
    wire_buf: BytesMut,
    body_buf: Option<BytesMut>,
    body_bytes_received: usize,
    expected_content_length: Option<u64>,
    request: Option<Box<L7Request>>,
}

struct PendingStreamWrite {
    remaining: Bytes,
    finish: bool,
    permits: Vec<tokio::sync::OwnedSemaphorePermit>,
    last_activity: Instant,
}

pub struct Http3Engine {
    endpoint: Endpoint,
    connections: HashMap<ConnectionHandle, Connection>,
    connection_signals: HashMap<ConnectionHandle, (u64, u16, u64, bool)>,
    control_streams: HashSet<ConnectionHandle>,
    streams: HashMap<(ConnectionHandle, StreamId), StreamSlot>,
    pending_writes: HashMap<(ConnectionHandle, StreamId), PendingStreamWrite>,
    total_pending_bytes: usize,
    config: Http3Config,
    transmit_buf: Vec<u8>,
    resp_buf: Vec<u8>,
    accepted_delta: u32,
    closed_delta: u32,
    handshake_delta: u32,
}

impl std::fmt::Debug for Http3Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http3Engine")
            .field("connections", &self.connections.len())
            .field("active_streams", &self.streams.len())
            .field("pending_writes", &self.pending_writes.len())
            .field("total_pending_bytes", &self.total_pending_bytes)
            .finish()
    }
}

impl Http3Engine {
    pub fn new(server_config: Arc<ServerConfig>) -> Self {
        Self::new_with_config(server_config, Http3Config::auto())
    }

    pub fn new_with_config(server_config: Arc<ServerConfig>, config: Http3Config) -> Self {
        let endpoint_config = Arc::new(EndpointConfig::default());
        let endpoint = Endpoint::new(endpoint_config, Some(server_config), false, None);
        Self {
            endpoint,
            connections: HashMap::new(),
            connection_signals: HashMap::new(),
            control_streams: HashSet::new(),
            streams: HashMap::new(),
            pending_writes: HashMap::new(),
            total_pending_bytes: 0,
            config,
            transmit_buf: Vec::with_capacity(65535),
            resp_buf: Vec::with_capacity(2048),
            accepted_delta: 0,
            closed_delta: 0,
            handshake_delta: 0,
        }
    }

    #[inline]
    pub fn take_telemetry_deltas(&mut self) -> (u32, u32, u32) {
        let deltas = (self.accepted_delta, self.closed_delta, self.handshake_delta);
        self.accepted_delta = 0;
        self.closed_delta = 0;
        self.handshake_delta = 0;
        deltas
    }

    pub fn handle_datagram(
        &mut self,
        now: Instant,
        remote_ip: u128,
        remote_port_be: u16,
        local_addr: Option<(u128, u16)>,
        data: &[u8],
    ) -> (Vec<OutgoingDatagram>, Vec<Http3RequestEvent>) {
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
        let forwarding = local_addr.map(|(lip, lport_be)| H3ForwardingAddrs {
            peer_ip: remote_ip,
            local_ip: lip,
            local_port_be: lport_be,
        });
        let mut outgoing = Vec::new();
        let mut ready_requests = Vec::new();

        self.resp_buf.clear();
        let bytes_mut = BytesMut::from(data);

        let event =
            self.endpoint
                .handle(now, remote, local_ip, None, bytes_mut, &mut self.resp_buf);

        if !self.resp_buf.is_empty() {
            outgoing.push(OutgoingDatagram {
                peer_ip: remote_ip,
                peer_port_be: remote_port_be,
                payload: Bytes::copy_from_slice(&self.resp_buf),
                segment_size: None,
            });
        }

        let mut active_handle = None;
        if let Some(event) = event {
            match event {
                quinn_proto::DatagramEvent::NewConnection(incoming) => {
                    let pending_hs = self
                        .connections
                        .values()
                        .filter(|c| c.is_handshaking())
                        .count();
                    if pending_hs < self.config.max_pending_handshakes as usize {
                        let mut accept_resp = Vec::new();
                        if let Ok((handle, conn)) =
                            self.endpoint.accept(incoming, now, &mut accept_resp, None)
                        {
                            if !accept_resp.is_empty() {
                                outgoing.push(OutgoingDatagram {
                                    peer_ip: remote_ip,
                                    peer_port_be: remote_port_be,
                                    payload: Bytes::from(accept_resp),
                                    segment_size: None,
                                });
                            }
                            self.connections.insert(handle, conn);
                            self.accepted_delta = self.accepted_delta.saturating_add(1);
                            active_handle = Some(handle);
                        }
                    } else {
                        let mut refuse_buf = Vec::new();
                        let _ = self.endpoint.refuse(incoming, &mut refuse_buf);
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
                let (conn_ja4, conn_tls_traits, mut conn_wire_traits, mut h3_settings_done) =
                    match self.connection_signals.get(&handle).copied() {
                        Some((j, t, w, done)) if j != 0 => (j, t, w, done),
                        _ => {
                            let (j, t) = velda_tls::extract_quic_signals(conn);
                            let w = velda_core::bitfield::WIRE_PROTO_H3
                                << velda_core::bitfield::WIRE_PROTO_SHIFT;
                            if j != 0 {
                                self.connection_signals.insert(handle, (j, t, w, false));
                            }
                            (j, t, w, false)
                        }
                    };
                if !conn.is_handshaking()
                    && !self.control_streams.contains(&handle)
                    && let Some(ctrl_stream_id) = conn.streams().open(Dir::Uni)
                {
                    let mut ctrl_buf = BytesMut::new();
                    encode_varint(stream_type::CONTROL, &mut ctrl_buf);
                    let settings = vec![
                        (settings_id::QPACK_MAX_TABLE_CAPACITY, 0),
                        (
                            settings_id::MAX_FIELD_SECTION_SIZE,
                            self.config.max_header_size as u64,
                        ),
                        (settings_id::QPACK_BLOCKED_STREAMS, 0),
                    ];
                    encode_frame(&Http3Frame::Settings(settings), &mut ctrl_buf);
                    let _ = conn.send_stream(ctrl_stream_id).write(&ctrl_buf);
                    if self.control_streams.insert(handle) {
                        self.handshake_delta = self.handshake_delta.saturating_add(1);
                    }
                }

                crate::server::response::drain_transmits(
                    conn,
                    now,
                    &mut self.transmit_buf,
                    &mut outgoing,
                );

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
                                        self.config.max_body_size,
                                        self.config.max_header_size,
                                        forwarding,
                                    );
                                }
                            }
                        }
                        Event::Stream(StreamEvent::Readable { id }) => {
                            if id.dir() == Dir::Uni {
                                if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
                                    let mut stack_buf = [0u8; 512];
                                    let mut stack_len = 0usize;
                                    while let Some(chunk) = chunks.next(65535).ok().flatten() {
                                        if !h3_settings_done && stack_len < stack_buf.len() {
                                            let take = (stack_buf.len() - stack_len)
                                                .min(chunk.bytes.len());
                                            stack_buf[stack_len..stack_len + take]
                                                .copy_from_slice(&chunk.bytes[..take]);
                                            stack_len += take;
                                        }
                                    }
                                    if !h3_settings_done
                                        && stack_len > 0
                                        && let Some(h3_wire) =
                                            try_parse_h3_control_settings(&stack_buf[..stack_len])
                                    {
                                        conn_wire_traits = h3_wire;
                                        h3_settings_done = true;
                                        self.connection_signals.insert(
                                            handle,
                                            (conn_ja4, conn_tls_traits, conn_wire_traits, true),
                                        );
                                    }
                                }
                            } else {
                                Self::process_readable_stream(
                                    handle,
                                    id,
                                    conn,
                                    &mut self.streams,
                                    &mut ready_requests,
                                    self.config.max_body_size,
                                    self.config.max_header_size,
                                    forwarding,
                                );
                            }
                        }
                        Event::Stream(StreamEvent::Writable { id }) => {
                            if let Some(pending) = self.pending_writes.get_mut(&(handle, id)) {
                                while !pending.remaining.is_empty() {
                                    match conn.send_stream(id).write(&pending.remaining) {
                                        Ok(n) if n > 0 => {
                                            self.total_pending_bytes =
                                                self.total_pending_bytes.saturating_sub(n);
                                            pending.remaining = pending.remaining.slice(n..);
                                            pending.last_activity = now;
                                        }
                                        _ => break,
                                    }
                                }
                                if pending.remaining.is_empty() {
                                    if pending.finish {
                                        let _ = conn.send_stream(id).finish();
                                    }
                                    pending.permits.clear();
                                    self.pending_writes.remove(&(handle, id));
                                }
                            }
                        }
                        Event::Stream(StreamEvent::Finished { .. }) => {}
                        Event::Stream(StreamEvent::Stopped { id, .. }) => {
                            self.streams.remove(&(handle, id));
                            if let Some(removed) = self.pending_writes.remove(&(handle, id)) {
                                self.total_pending_bytes = self
                                    .total_pending_bytes
                                    .saturating_sub(removed.remaining.len());
                            }
                        }
                        Event::ConnectionLost { reason } => {
                            tracing::warn!(handle = ?handle, reason = ?reason, "HTTP/3 server connection lost in datagram event");
                            is_lost = true;
                        }
                        _ => {}
                    }
                }
                for req_ev in &mut ready_requests[ready_start..] {
                    req_ev.request.state.is_tls = true;
                    req_ev.request.state.ja4 = conn_ja4;
                    req_ev.request.state.tls_traits = conn_tls_traits;
                    let req_wire = req_ev.request.state.wire_traits();
                    req_ev
                        .request
                        .state
                        .set_wire_traits(conn_wire_traits | req_wire);
                }

                if !self.pending_writes.is_empty() {
                    let mut finished_streams = Vec::new();
                    for (&(h, sid), pending) in self.pending_writes.iter_mut() {
                        if h == handle {
                            while !pending.remaining.is_empty() {
                                match conn.send_stream(sid).write(&pending.remaining) {
                                    Ok(n) if n > 0 => {
                                        self.total_pending_bytes =
                                            self.total_pending_bytes.saturating_sub(n);
                                        pending.remaining = pending.remaining.slice(n..);
                                        pending.last_activity = now;
                                    }
                                    _ => break,
                                }
                            }
                            if pending.remaining.is_empty() {
                                if pending.finish {
                                    let _ = conn.send_stream(sid).finish();
                                }
                                pending.permits.clear();
                                finished_streams.push(sid);
                            }
                        }
                    }
                    for sid in finished_streams {
                        self.pending_writes.remove(&(handle, sid));
                    }
                }

                crate::server::response::drain_transmits(
                    conn,
                    now,
                    &mut self.transmit_buf,
                    &mut outgoing,
                );
            }

            if is_lost {
                self.remove_connection(handle);
            }
        }

        (outgoing, ready_requests)
    }

    fn remove_connection(&mut self, handle: ConnectionHandle) {
        if self.connections.remove(&handle).is_some() {
            self.closed_delta = self.closed_delta.saturating_add(1);
        }
        self.connection_signals.remove(&handle);
        self.control_streams.remove(&handle);
        self.streams.retain(|(h, _), _| *h != handle);
        self.pending_writes.retain(|(h, _), write| {
            if *h == handle {
                self.total_pending_bytes = self
                    .total_pending_bytes
                    .saturating_sub(write.remaining.len());
                false
            } else {
                true
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn process_readable_stream(
        handle: ConnectionHandle,
        id: StreamId,
        conn: &mut Connection,
        streams: &mut HashMap<(ConnectionHandle, StreamId), StreamSlot>,
        ready_requests: &mut Vec<Http3RequestEvent>,
        max_body_size: usize,
        max_header_size: usize,
        forwarding: Option<H3ForwardingAddrs>,
    ) {
        let slot = streams.entry((handle, id)).or_default();
        let mut stream_finished = false;
        let mut payload_too_large = false;

        if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
            loop {
                match chunks.next(65535) {
                    Ok(Some(chunk)) => {
                        if slot.wire_buf.len() + chunk.bytes.len() > max_body_size + 65536 {
                            payload_too_large = true;
                            break;
                        }
                        slot.wire_buf.extend_from_slice(&chunk.bytes);
                    }
                    Ok(None) => {
                        stream_finished = true;
                        break;
                    }
                    Err(quinn_proto::ReadError::Blocked) => {
                        break;
                    }
                    Err(quinn_proto::ReadError::Reset(_)) => {
                        streams.remove(&(handle, id));
                        return;
                    }
                }
            }
            let _ = chunks.finalize();
        }

        if payload_too_large {
            let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                error_code::H3_MESSAGE_ERROR as u32,
            ));
            streams.remove(&(handle, id));
            return;
        }

        loop {
            match decode_frame(&mut slot.wire_buf) {
                Ok(Some(frame)) => match frame {
                    Http3Frame::Headers(payload) => {
                        if slot.request.is_some() {
                            if payload.len() > max_header_size {
                                let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                    error_code::H3_MESSAGE_ERROR as u32,
                                ));
                                streams.remove(&(handle, id));
                                return;
                            }
                            continue;
                        }
                        let ingress_nanos = velda_core::clock::now_unix_nanos();
                        let (_id, req_id) = velda_core::request_id::next_request_id(ingress_nanos);
                        match decode_qpack_ingress_with_limit(
                            &payload,
                            H3IngressEnrich {
                                request_id: req_id,
                                forwarding,
                            },
                            max_header_size,
                        ) {
                            Ok(decoded) => {
                                let is_connect =
                                    decoded.method == Some(velda_core::HttpMethod::Connect);
                                let (Some(method), Some(uri)) = (decoded.method, decoded.uri)
                                else {
                                    tracing::warn!(
                                        "Rejecting HTTP/3 request missing required :method or :path pseudo-header"
                                    );
                                    let _ =
                                        conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                            error_code::H3_MESSAGE_ERROR as u32,
                                        ));
                                    streams.remove(&(handle, id));
                                    return;
                                };
                                if !is_connect && !decoded.has_scheme {
                                    let _ =
                                        conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                            error_code::H3_MESSAGE_ERROR as u32,
                                        ));
                                    streams.remove(&(handle, id));
                                    return;
                                }
                                slot.expected_content_length = decoded.declared_content_length;
                                let mut req = L7Request::new(
                                    method,
                                    uri,
                                    http::Version::HTTP_3,
                                    decoded.headers,
                                    Body::Empty,
                                );
                                req.ingress_time_nanos = ingress_nanos;
                                req.state.ingress_time_nanos = ingress_nanos;
                                req.state.set_wire_traits(decoded.pseudo_order as u64);
                                slot.request = Some(Box::new(req));
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "Failed to decode QPACK headers");
                                let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                    error_code::H3_MESSAGE_ERROR as u32,
                                ));
                                streams.remove(&(handle, id));
                                return;
                            }
                        }
                    }
                    Http3Frame::Data(payload) => {
                        let Some(ref mut req) = slot.request else {
                            let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                error_code::H3_FRAME_UNEXPECTED as u32,
                            ));
                            streams.remove(&(handle, id));
                            return;
                        };
                        let new_body_len = slot.body_bytes_received.saturating_add(payload.len());
                        if new_body_len > max_body_size
                            || slot
                                .expected_content_length
                                .is_some_and(|cl| (new_body_len as u64) > cl)
                        {
                            let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                                error_code::H3_MESSAGE_ERROR as u32,
                            ));
                            streams.remove(&(handle, id));
                            return;
                        }
                        slot.body_bytes_received = new_body_len;
                        match req.body {
                            Body::Empty => {
                                if let Some(ref mut body_buf) = slot.body_buf {
                                    body_buf.extend_from_slice(&payload);
                                } else {
                                    req.body = Body::Bytes(payload);
                                }
                            }
                            Body::Bytes(_) | Body::Region(_) => {
                                let existing = req.body.as_slice();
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
                        }
                    }
                    Http3Frame::Settings(_) | Http3Frame::GoAway(_) | Http3Frame::CancelPush(_) => {
                        let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                            error_code::H3_FRAME_UNEXPECTED as u32,
                        ));
                        streams.remove(&(handle, id));
                        return;
                    }
                    _ => {}
                },
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(error = %e, "Malformed HTTP/3 frame on stream");
                    let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                        error_code::H3_FRAME_ERROR as u32,
                    ));
                    streams.remove(&(handle, id));
                    return;
                }
            }
        }

        if stream_finished {
            if let Some(mut slot) = streams.remove(&(handle, id)) {
                if let Some(mut req) = slot.request.take() {
                    if let Some(expected_cl) = slot.expected_content_length
                        && (slot.body_bytes_received as u64) != expected_cl
                    {
                        let _ = conn.recv_stream(id).stop(quinn_proto::VarInt::from_u32(
                            error_code::H3_MESSAGE_ERROR as u32,
                        ));
                        return;
                    }
                    if let Some(buf) = slot.body_buf.take() {
                        req.body = Body::Bytes(buf.freeze());
                    }
                    let is_early_data = conn.is_handshaking();
                    ready_requests.push(Http3RequestEvent {
                        handle,
                        stream_id: id,
                        request: *req,
                        is_early_data,
                    });
                } else {
                    tracing::warn!(handle = ?handle, stream = %id, "Stream finished but slot.request was None!");
                }
            } else {
                tracing::warn!(handle = ?handle, stream = %id, "Stream finished but slot was not in streams!");
            }
        }
    }

    pub fn handle_timeouts(&mut self, now: Instant) -> Vec<OutgoingDatagram> {
        let mut outgoing = Vec::new();
        let mut closed_handles = Vec::new();

        let stall_timeout = std::time::Duration::from_millis(self.config.idle_timeout_ms / 2)
            .clamp(
                std::time::Duration::from_secs(5),
                std::time::Duration::from_secs(30),
            );
        let mut evicted_streams = Vec::new();
        for (&(handle, stream_id), write) in self.pending_writes.iter_mut() {
            if now.saturating_duration_since(write.last_activity) > stall_timeout {
                evicted_streams.push((handle, stream_id, write.remaining.len()));
                if let Some(conn) = self.connections.get_mut(&handle) {
                    let _ = conn
                        .send_stream(stream_id)
                        .reset(quinn_proto::VarInt::from_u32(
                            crate::proto::frame::error_code::H3_REQUEST_CANCELLED as u32,
                        ));
                }
            } else if let Some(conn) = self.connections.get_mut(&handle) {
                while !write.remaining.is_empty() {
                    match conn.send_stream(stream_id).write(&write.remaining) {
                        Ok(n) if n > 0 => {
                            self.total_pending_bytes = self.total_pending_bytes.saturating_sub(n);
                            write.remaining = write.remaining.slice(n..);
                            write.last_activity = now;
                        }
                        _ => break,
                    }
                }
                if write.remaining.is_empty() {
                    if write.finish {
                        let _ = conn.send_stream(stream_id).finish();
                    }
                    write.permits.clear();
                    evicted_streams.push((handle, stream_id, 0));
                }
            }
        }
        for (handle, stream_id, len) in evicted_streams {
            self.pending_writes.remove(&(handle, stream_id));
            self.total_pending_bytes = self.total_pending_bytes.saturating_sub(len);
        }

        for (&handle, conn) in self.connections.iter_mut() {
            let mut handle_timeout = false;
            if let Some(timeout) = conn.poll_timeout()
                && timeout <= now + std::time::Duration::from_millis(1)
            {
                conn.handle_timeout(now.max(timeout));
                handle_timeout = true;
            }

            crate::server::response::drain_transmits(
                conn,
                now,
                &mut self.transmit_buf,
                &mut outgoing,
            );

            if handle_timeout {
                while let Some(event) = conn.poll() {
                    if let Event::ConnectionLost { reason } = event {
                        tracing::warn!(handle = ?handle, reason = ?reason, "HTTP/3 server connection lost in timeout handler");
                        closed_handles.push(handle);
                    }
                }
            }
        }

        for handle in closed_handles {
            self.remove_connection(handle);
        }

        outgoing
    }

    pub fn send_response(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        stream_id: StreamId,
        response: &L7Response,
    ) -> Result<Vec<OutgoingDatagram>, Http3Outcome> {
        let conn = self
            .connections
            .get_mut(&handle)
            .ok_or_else(|| Http3Outcome::H3("Connection not found".into()))?;

        let (outgoing, remaining) = crate::server::response::send_response(
            conn,
            stream_id,
            response,
            &mut self.transmit_buf,
            now,
        )?;

        if let Some(rem) = remaining {
            if self.total_pending_bytes + rem.len() > self.config.max_pending_bytes {
                let _ = conn
                    .send_stream(stream_id)
                    .reset(quinn_proto::VarInt::from_u32(
                        crate::proto::frame::error_code::H3_REQUEST_CANCELLED as u32,
                    ));
                return Err(Http3Outcome::H3(
                    "HTTP/3 response pending buffer overflow: client throttled or slow reader"
                        .into(),
                ));
            }
            self.total_pending_bytes += rem.len();
            self.pending_writes.insert(
                (handle, stream_id),
                PendingStreamWrite {
                    remaining: rem,
                    finish: true,
                    permits: Vec::new(),
                    last_activity: now,
                },
            );
        }

        Ok(outgoing)
    }

    pub fn send_response_head(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        stream_id: StreamId,
        status: StatusCode,
        headers: &velda_core::HeaderWorkspace,
    ) -> Result<Vec<OutgoingDatagram>, Http3Outcome> {
        let conn = self
            .connections
            .get_mut(&handle)
            .ok_or_else(|| Http3Outcome::H3("Connection not found".into()))?;

        crate::server::response::send_response_head(
            conn,
            stream_id,
            status,
            headers,
            &mut self.transmit_buf,
            now,
        )
    }

    pub fn send_data_chunk(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        stream_id: StreamId,
        chunk: &Bytes,
        finish: bool,
        permit: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<Vec<OutgoingDatagram>, Http3Outcome> {
        let conn = self
            .connections
            .get_mut(&handle)
            .ok_or_else(|| Http3Outcome::H3("Connection not found".into()))?;

        if let Some(pending) = self.pending_writes.get_mut(&(handle, stream_id)) {
            if !chunk.is_empty() {
                let encoded_chunk = crate::server::response::encode_data_frame(chunk);
                if self.total_pending_bytes + encoded_chunk.len() > self.config.max_pending_bytes {
                    let _ = conn
                        .send_stream(stream_id)
                        .reset(quinn_proto::VarInt::from_u32(
                            crate::proto::frame::error_code::H3_REQUEST_CANCELLED as u32,
                        ));
                    return Err(Http3Outcome::H3(
                        "HTTP/3 response pending buffer overflow: client throttled or slow reader"
                            .into(),
                    ));
                }
                self.total_pending_bytes += encoded_chunk.len();
                let mut combined =
                    BytesMut::with_capacity(pending.remaining.len() + encoded_chunk.len());
                combined.extend_from_slice(&pending.remaining);
                combined.extend_from_slice(&encoded_chunk);
                pending.remaining = combined.freeze();
            }
            if finish {
                pending.finish = true;
            }
            if let Some(p) = permit {
                pending.permits.push(p);
            }
            pending.last_activity = now;
            return Ok(Vec::new());
        }

        let (outgoing, remaining) = crate::server::response::send_data_chunk(
            conn,
            stream_id,
            chunk,
            finish,
            &mut self.transmit_buf,
            now,
        )?;

        if let Some(rem) = remaining {
            if self.total_pending_bytes + rem.len() > self.config.max_pending_bytes {
                let _ = conn
                    .send_stream(stream_id)
                    .reset(quinn_proto::VarInt::from_u32(
                        crate::proto::frame::error_code::H3_REQUEST_CANCELLED as u32,
                    ));
                return Err(Http3Outcome::H3(
                    "HTTP/3 response pending buffer overflow: client throttled or slow reader"
                        .into(),
                ));
            }
            self.total_pending_bytes += rem.len();
            let mut permits = Vec::with_capacity(1);
            if let Some(p) = permit {
                permits.push(p);
            }
            if let Some(old) = self.pending_writes.insert(
                (handle, stream_id),
                PendingStreamWrite {
                    remaining: rem,
                    finish,
                    permits,
                    last_activity: now,
                },
            ) {
                self.total_pending_bytes =
                    self.total_pending_bytes.saturating_sub(old.remaining.len());
            }
        } else {
            drop(permit);
        }

        Ok(outgoing)
    }

    #[inline]
    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    #[inline]
    pub fn active_stream_count(&self) -> usize {
        self.streams.len()
    }

    #[inline]
    pub fn poll_timeout(&mut self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        for conn in self.connections.values_mut() {
            if let Some(t) = conn.poll_timeout() {
                earliest = Some(match earliest {
                    Some(cur) => cur.min(t),
                    None => t,
                });
            }
        }
        if !self.pending_writes.is_empty() {
            let soon = Instant::now() + std::time::Duration::from_millis(5);
            earliest = Some(match earliest {
                Some(cur) => cur.min(soon),
                None => soon,
            });
        }
        earliest
    }
}

fn try_parse_h3_control_settings(raw: &[u8]) -> Option<u64> {
    use velda_core::bitfield::*;

    let (stype, consumed) = crate::proto::frame::decode_varint_slice(raw)?;
    if stype != stream_type::CONTROL {
        return None;
    }
    let rest = raw.get(consumed..)?;
    let (ftype, ft_len) = crate::proto::frame::decode_varint_slice(rest)?;
    if ftype != 0x04 {
        return None;
    }
    let after_type = rest.get(ft_len..)?;
    let (flen, fl_len) = crate::proto::frame::decode_varint_slice(after_type)?;
    let payload_len = usize::try_from(flen).ok()?;
    let mut payload = after_type.get(fl_len..fl_len.checked_add(payload_len)?)?;

    let mut traits: u64 = WIRE_PROTO_H3 << WIRE_PROTO_SHIFT;
    let mut odd = false;
    while !payload.is_empty() {
        let (id, id_len) = crate::proto::frame::decode_varint_slice(payload)?;
        payload = payload.get(id_len..)?;
        let (val, val_len) = crate::proto::frame::decode_varint_slice(payload)?;
        payload = payload.get(val_len..)?;

        match id {
            settings_id::QPACK_MAX_TABLE_CAPACITY => {
                let cls = match val {
                    0 => 1,
                    4096 => 2,
                    16384 => 4,
                    65536 => 3,
                    _ => {
                        odd = true;
                        5
                    }
                };
                traits = (traits & !WIRE_HDR_TABLE_MASK) | ((cls as u64) << WIRE_HDR_TABLE_SHIFT);
            }
            settings_id::MAX_FIELD_SECTION_SIZE => {
                if val < 1024 {
                    odd = true;
                }
            }
            settings_id::QPACK_BLOCKED_STREAMS => {
                let cls = match val {
                    0 => 4,
                    1..=100 => 1,
                    101..=1000 => 2,
                    _ => 3,
                };
                traits =
                    (traits & !WIRE_MAX_STREAMS_MASK) | ((cls as u64) << WIRE_MAX_STREAMS_SHIFT);
            }
            0x08 | 0x33 => {}
            _ => {
                if id < 0x21 || !(id - 0x21).is_multiple_of(0x1f) {
                    odd = true;
                }
            }
        }
    }
    if odd {
        traits |= WIRE_FLAG_ODD_SETTINGS;
    }
    Some(traits)
}
