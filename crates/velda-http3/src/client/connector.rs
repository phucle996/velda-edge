use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use quinn_proto::{ClientConfig, Dir, Endpoint, EndpointConfig, Event};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use velda_core::{L7Request, L7Response};

use super::driver::{ClientCommand, run_client_driver};
use super::response::Http3StreamResponse;
use crate::config::Http3Config;
use crate::outcome::Http3Outcome;
use crate::proto::frame::{
    Http3Frame, encode_frame, encode_varint, frame_id, settings_id, stream_type,
};
use crate::proto::qpack::encode_qpack_request;

#[derive(Clone)]
pub struct Http3StreamSender {
    pub(crate) stream_id: quinn_proto::StreamId,
    pub(crate) command_tx: mpsc::Sender<ClientCommand>,
}

impl Http3StreamSender {
    #[inline]
    pub async fn send_chunk(&self, chunk: bytes::Bytes) -> Result<(), Http3Outcome> {
        self.send_chunk_fin(chunk, false).await
    }

    #[inline]
    pub async fn send_chunk_fin(
        &self,
        chunk: bytes::Bytes,
        is_fin: bool,
    ) -> Result<(), Http3Outcome> {
        let cmd = ClientCommand::SendChunk {
            stream_id: self.stream_id,
            chunk,
            is_fin,
        };
        match self.command_tx.try_send(cmd) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(cmd)) => self
                .command_tx
                .send(cmd)
                .await
                .map_err(|_| Http3Outcome::ConnectionClosed),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Http3Outcome::ConnectionClosed),
        }
    }

    #[inline]
    pub async fn finish(&self) -> Result<(), Http3Outcome> {
        self.send_chunk_fin(bytes::Bytes::new(), true).await
    }
}

#[derive(Clone)]
pub struct Http3Client {
    command_tx: mpsc::Sender<ClientCommand>,
    target_ip: u128,
    target_port_be: u16,
}

#[inline]
fn encode_h3_request_wire(req: &L7Request) -> BytesMut {
    let mut header_buf = BytesMut::new();
    encode_qpack_request(&req.method, &req.uri, &req.headers, &mut header_buf);
    let header_len = header_buf.len();
    let header_frame = Http3Frame::Headers(header_buf.freeze());

    let b = req.body.as_slice();
    let mut wire_buf =
        BytesMut::with_capacity(header_len.saturating_add(b.len()).saturating_add(24));
    encode_frame(&header_frame, &mut wire_buf);
    if !b.is_empty() {
        encode_varint(frame_id::DATA, &mut wire_buf);
        encode_varint(b.len() as u64, &mut wire_buf);
        wire_buf.extend_from_slice(b);
    }
    wire_buf
}

impl Http3Client {
    pub async fn send_request(&self, req: &L7Request) -> Result<L7Response, Http3Outcome> {
        let wire_buf = encode_h3_request_wire(req);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(ClientCommand::SendRequest {
                method: req.method,
                wire_buf,
                reply_tx,
            })
            .await
            .map_err(|_| Http3Outcome::ConnectionClosed)?;

        reply_rx.await.map_err(|_| Http3Outcome::ConnectionClosed)?
    }

    pub async fn send_stream_request(
        &self,
        req: &L7Request,
    ) -> Result<Http3StreamResponse, Http3Outcome> {
        let wire_buf = encode_h3_request_wire(req);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(ClientCommand::SendStreamRequest {
                method: req.method,
                wire_buf,
                reply_tx,
            })
            .await
            .map_err(|_| Http3Outcome::ConnectionClosed)?;

        reply_rx.await.map_err(|_| Http3Outcome::ConnectionClosed)?
    }

    pub async fn open_stream(
        &self,
        method: impl Into<velda_core::HttpMethod>,
        uri: &http::Uri,
        headers: &velda_core::HeaderWorkspace,
        initial_chunk: Option<&[u8]>,
        is_fin: bool,
    ) -> Result<
        (
            Http3StreamSender,
            oneshot::Receiver<Result<Http3StreamResponse, Http3Outcome>>,
        ),
        Http3Outcome,
    > {
        let method = method.into();
        let mut header_buf = BytesMut::new();
        encode_qpack_request(&method, uri, headers, &mut header_buf);
        let header_len = header_buf.len();
        let header_frame = Http3Frame::Headers(header_buf.freeze());

        let chunk_len = initial_chunk.map_or(0, <[u8]>::len);
        let mut wire_buf =
            BytesMut::with_capacity(header_len.saturating_add(chunk_len).saturating_add(24));
        encode_frame(&header_frame, &mut wire_buf);
        if let Some(chunk) = initial_chunk
            && !chunk.is_empty()
        {
            encode_varint(frame_id::DATA, &mut wire_buf);
            encode_varint(chunk.len() as u64, &mut wire_buf);
            wire_buf.extend_from_slice(chunk);
        }

        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(ClientCommand::OpenStream {
                method,
                wire_buf,
                is_fin,
                reply_tx,
            })
            .await
            .map_err(|_| Http3Outcome::ConnectionClosed)?;

        reply_rx.await.map_err(|_| Http3Outcome::ConnectionClosed)?
    }

    #[inline]
    pub fn target(&self) -> (u128, u16) {
        (self.target_ip, self.target_port_be)
    }

    #[inline]
    pub fn is_closed(&self) -> bool {
        self.command_tx.is_closed()
    }

    pub async fn close(&self) {
        let _ = self.command_tx.send(ClientCommand::Close).await;
    }
}

fn tune_udp_socket(sock: &socket2::Socket) {
    let topology = velda_core::hardware::global_hardware_topology();
    let total_ram = topology.memory.total_bytes;
    let desired_buf = ((total_ram / 1024) as usize).clamp(256 * 1024, 2 * 1024 * 1024);

    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let fd = sock.as_raw_fd();

        let buf_size_c = desired_buf as libc::c_int;
        // SAFETY: fd is a valid open socket owned by sock; buf_size_c is a valid c_int with matching socklen_t.
        unsafe {
            let ret_rcv = libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVBUFFORCE,
                &buf_size_c as *const _ as *const libc::c_void,
                std::mem::size_of_val(&buf_size_c) as libc::socklen_t,
            );
            if ret_rcv != 0 {
                let _ = sock.set_recv_buffer_size(desired_buf);
            }

            let ret_snd = libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_SNDBUFFORCE,
                &buf_size_c as *const _ as *const libc::c_void,
                std::mem::size_of_val(&buf_size_c) as libc::socklen_t,
            );
            if ret_snd != 0 {
                let _ = sock.set_send_buffer_size(desired_buf);
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = sock.set_recv_buffer_size(desired_buf);
        let _ = sock.set_send_buffer_size(desired_buf);
    }
}

pub async fn connect(
    target_ip: u128,
    target_port_be: u16,
    server_name: &str,
    config: &Http3Config,
    mut client_cfg: ClientConfig,
    driver_runtime: Option<&tokio::runtime::Handle>,
) -> Result<Http3Client, Http3Outcome> {
    let is_v4 = velda_core::lut::ip::is_v4_u128(target_ip);
    let target: std::net::SocketAddr = if is_v4 {
        std::net::SocketAddr::V4(velda_core::lut::ip::v4itoaddr(target_ip, target_port_be))
    } else {
        std::net::SocketAddr::V6(velda_core::lut::ip::v6itoaddr(target_ip, target_port_be))
    };

    let domain = if is_v4 {
        socket2::Domain::IPV4
    } else {
        socket2::Domain::IPV6
    };
    let sock =
        socket2::Socket::new(domain, socket2::Type::DGRAM, None).map_err(Http3Outcome::Io)?;
    tune_udp_socket(&sock);
    sock.set_nonblocking(true).map_err(Http3Outcome::Io)?;
    let bind_addr: std::net::SocketAddr = if is_v4 {
        "0.0.0.0:0".parse().unwrap()
    } else {
        "[::]:0".parse().unwrap()
    };
    sock.bind(&bind_addr.into()).map_err(Http3Outcome::Io)?;
    let _ = sock.connect(&target.into());
    let std_socket: std::net::UdpSocket = sock.into();
    let socket = Arc::new(UdpSocket::from_std(std_socket).map_err(Http3Outcome::Io)?);

    let endpoint_config = Arc::new(EndpointConfig::default());
    let mut endpoint = Endpoint::new(endpoint_config, None, false, None);

    client_cfg.transport_config(Arc::new(config.build_transport_config()));
    let now = Instant::now();
    let (_, mut conn) = endpoint
        .connect(now, client_cfg, target, server_name)
        .map_err(|e| Http3Outcome::H3(format!("Failed to initiate connect to {target}: {e}")))?;

    let mut transmit_buf = Vec::with_capacity(65535);
    let mut socket_recv_buf = vec![0u8; 65535];
    let mut resp_buf = Vec::new();

    let handshake_start = Instant::now();
    let handshake_timeout = Duration::from_millis(config.idle_timeout_ms.max(5000));

    while conn.is_handshaking() {
        if handshake_start.elapsed() > handshake_timeout {
            return Err(Http3Outcome::H3(format!(
                "HTTP/3 QUIC handshake to {target} timed out"
            )));
        }

        transmit_buf.clear();
        while let Some(transmit) = conn.poll_transmit(Instant::now(), 1, &mut transmit_buf) {
            if transmit.size > 0 {
                let _ = socket
                    .send_to(&transmit_buf[..transmit.size], transmit.destination)
                    .await;
            }
            transmit_buf.clear();
        }

        tokio::select! {
            res = socket.recv_from(&mut socket_recv_buf) => {
                let (len, from_addr) = res.map_err(Http3Outcome::Io)?;
                let now = Instant::now();
                let payload = BytesMut::from(&socket_recv_buf[..len]);
                resp_buf.clear();
                if let Some(quinn_proto::DatagramEvent::ConnectionEvent(_, ce)) =
                    endpoint.handle(now, from_addr, None, None, payload, &mut resp_buf)
                {
                    conn.handle_event(ce);
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(5)) => {
                let now = Instant::now();
                if let Some(timeout) = conn.poll_timeout()
                    && timeout <= now
                {
                    conn.handle_timeout(now);
                }
            }
        }

        while let Some(event) = conn.poll() {
            if let Event::ConnectionLost { reason } = event {
                return Err(Http3Outcome::H3(format!(
                    "HTTP/3 QUIC connection to {target} failed during handshake: {reason}"
                )));
            }
        }
    }

    if conn.is_drained() {
        return Err(Http3Outcome::ConnectionClosed);
    }

    if let Some(ctrl_stream_id) = conn.streams().open(Dir::Uni) {
        let mut ctrl_buf = BytesMut::new();
        encode_varint(stream_type::CONTROL, &mut ctrl_buf);
        let settings = vec![
            (
                settings_id::QPACK_MAX_TABLE_CAPACITY,
                config.max_qpack_table_capacity as u64,
            ),
            (
                settings_id::MAX_FIELD_SECTION_SIZE,
                config.max_header_size as u64,
            ),
            (settings_id::QPACK_BLOCKED_STREAMS, 0),
        ];
        encode_frame(&Http3Frame::Settings(settings), &mut ctrl_buf);
        let _ = conn.send_stream(ctrl_stream_id).write(&ctrl_buf);

        transmit_buf.clear();
        while let Some(transmit) = conn.poll_transmit(Instant::now(), 1, &mut transmit_buf) {
            if transmit.size > 0 {
                let _ = socket
                    .send_to(&transmit_buf[..transmit.size], transmit.destination)
                    .await;
            }
            transmit_buf.clear();
        }
    }

    let (command_tx, command_rx) = mpsc::channel(4096);
    let driver = run_client_driver(
        socket,
        endpoint,
        conn,
        command_rx,
        command_tx.clone(),
        config.max_body_size,
    );
    if let Some(rt) = driver_runtime {
        rt.spawn(driver);
    } else {
        tokio::spawn(driver);
    }

    Ok(Http3Client {
        command_tx,
        target_ip,
        target_port_be,
    })
}

pub use super::header::{resolve_sni, strip_port};

pub fn default_client_config() -> Result<ClientConfig, Http3Outcome> {
    let rustls_client = velda_tls::client::build_insecure_tls13_client_config(vec![b"h3".to_vec()]);
    velda_tls::client::build_quic_client_config(rustls_client)
        .map_err(|e| Http3Outcome::H3(format!("QUIC crypto config error: {e}")))
}
