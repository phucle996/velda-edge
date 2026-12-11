use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use quinn_proto::{ClientConfig, Endpoint, EndpointConfig, Event};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use velda_core::{L7Request, L7Response};

use super::driver::{ClientCommand, run_client_driver};
use crate::config::GrpcConfig;
use crate::outcome::GrpcOutcome;
use crate::udp::wire::{UdpFrame, encode_qpack_request, encode_udp_frame, encode_varint};

#[derive(Clone)]
pub struct GrpcUdpClient {
    command_tx: mpsc::Sender<ClientCommand>,
    target_ip: u128,
    target_port_be: u16,
}

impl GrpcUdpClient {
    pub async fn send_request(&self, req: &L7Request) -> Result<L7Response, GrpcOutcome> {
        let mut header_buf = BytesMut::new();
        encode_qpack_request(&req.method, &req.uri, &req.headers, &mut header_buf);
        let header_len = header_buf.len();

        let b = req.body.as_slice();
        let mut wire_buf =
            BytesMut::with_capacity(header_len.saturating_add(b.len()).saturating_add(24));
        encode_udp_frame(&UdpFrame::Headers(header_buf.freeze()), &mut wire_buf);
        if !b.is_empty() {
            encode_varint(0x00, &mut wire_buf);
            encode_varint(b.len() as u64, &mut wire_buf);
            wire_buf.extend_from_slice(b);
        }

        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(ClientCommand::SendRequest { wire_buf, reply_tx })
            .await
            .map_err(|_| GrpcOutcome::Protocol("connection closed".into()))?;

        reply_rx
            .await
            .map_err(|_| GrpcOutcome::Protocol("connection closed".into()))?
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

pub fn default_client_config() -> Result<ClientConfig, GrpcOutcome> {
    let rustls_client = velda_tls::client::build_insecure_tls13_client_config(vec![
        b"grpc-exp".to_vec(),
        b"h3".to_vec(),
    ]);
    velda_tls::client::build_quic_client_config(rustls_client)
        .map_err(|e| GrpcOutcome::Internal(format!("QUIC crypto config error: {e}")))
}

pub async fn connect(
    target_ip: u128,
    target_port_be: u16,
    server_name: &str,
    config: &GrpcConfig,
    client_cfg: ClientConfig,
    driver_runtime: Option<&tokio::runtime::Handle>,
) -> Result<GrpcUdpClient, GrpcOutcome> {
    let is_v4 = velda_core::lut::ip::is_v4_u128(target_ip);
    let target = if is_v4 {
        std::net::SocketAddr::V4(velda_core::lut::ip::v4itoaddr(target_ip, target_port_be))
    } else {
        std::net::SocketAddr::V6(velda_core::lut::ip::v6itoaddr(target_ip, target_port_be))
    };
    let bind_addr: std::net::SocketAddr = if is_v4 {
        "0.0.0.0:0".parse().unwrap()
    } else {
        "[::]:0".parse().unwrap()
    };
    let socket = Arc::new(UdpSocket::bind(bind_addr).await.map_err(GrpcOutcome::Io)?);

    let endpoint_config = Arc::new(EndpointConfig::default());
    let mut endpoint = Endpoint::new(endpoint_config, None, false, None);

    let now = Instant::now();
    let (_, mut conn) = endpoint
        .connect(now, client_cfg, target, server_name)
        .map_err(|e| {
            GrpcOutcome::Internal(format!("Failed to initiate QUIC connect to {target}: {e}"))
        })?;

    let mut transmit_buf = Vec::with_capacity(65535);
    let mut socket_recv_buf = vec![0u8; 65535];
    let mut resp_buf = Vec::new();

    let handshake_start = Instant::now();
    let handshake_timeout = Duration::from_millis(config.max_call_duration_ms.max(5000));

    while conn.is_handshaking() {
        if handshake_start.elapsed() > handshake_timeout {
            return Err(GrpcOutcome::Timeout);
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
                let (len, from_addr) = res.map_err(GrpcOutcome::Io)?;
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
                return Err(GrpcOutcome::Protocol(format!(
                    "gRPC QUIC connection to {target} failed during handshake: {reason}"
                )));
            }
        }
    }

    if conn.is_drained() {
        return Err(GrpcOutcome::Protocol("QUIC connection drained".into()));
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

    let (command_tx, command_rx) = mpsc::channel(256);
    let driver = run_client_driver(socket, endpoint, conn, command_rx, config.max_message_size);
    if let Some(rt) = driver_runtime {
        rt.spawn(driver);
    } else {
        tokio::spawn(driver);
    }

    Ok(GrpcUdpClient {
        command_tx,
        target_ip,
        target_port_be,
    })
}
