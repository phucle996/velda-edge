use bytes::Bytes;
use http::{StatusCode, Version};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::net::UdpSocket;
use tokio::time::{Duration, interval};
use velda_core::{Body, HeaderWorkspace, L7Response};
use velda_http3::quinn_proto::ServerConfig;
use velda_http3::server::connection::Http3Engine;

fn peer_addr(ip: u128, port_be: u16) -> SocketAddr {
    if velda_core::lut::ip::is_v4_u128(ip) {
        SocketAddr::V4(velda_core::lut::ip::v4itoaddr(ip, port_be))
    } else {
        SocketAddr::V6(velda_core::lut::ip::v6itoaddr(ip, port_be))
    }
}

pub(crate) async fn run(
    addr: SocketAddr,
    server_config: Arc<ServerConfig>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let socket = Arc::new(UdpSocket::bind(addr).await?);
    tracing::info!(addr = %addr, "HTTP/3 Router (QUIC UDP) listening");

    let mut engine = Http3Engine::new(server_config);
    let mut buf = vec![0u8; 65535];
    let mut ticker = interval(Duration::from_millis(5));

    let pong_bytes = Bytes::from_static(b"pong");
    let sse_bytes = Bytes::from_static(b"event: ping\ndata: heartbeat\n\n");
    let payload_12kb = Bytes::from(vec![b'A'; 12 * 1024]);
    let payload_1mb = Bytes::from(vec![b'B'; 1024 * 1024]);
    let payload_64kb = Bytes::from(vec![b'C'; 64 * 1024]);
    let payload_10mb = Bytes::from(vec![b'D'; 10 * 1024 * 1024]);

    loop {
        tokio::select! {
            recv_res = socket.recv_from(&mut buf) => {
                let Ok((len, peer)) = recv_res else {
                    continue;
                };
                let now = Instant::now();
                let (peer_ip, peer_port_be) = match peer {
                    SocketAddr::V4(v4) => (
                        velda_core::lut::ip::v4_to_u128(v4.ip().to_bits()),
                        v4.port().to_be(),
                    ),
                    SocketAddr::V6(v6) => (v6.ip().to_bits(), v6.port().to_be()),
                };
                let (outgoing, requests) =
                    engine.handle_datagram(now, peer_ip, peer_port_be, None, &buf[..len]);

                for out in outgoing {
                    let _ = socket.send_to(&out.payload, peer_addr(out.peer_ip, out.peer_port_be)).await;
                }

                for req_event in requests {
                    let path = req_event.request.uri.path();
                    let method = req_event.request.method;
                    let now = Instant::now();

                    let (content_type, body) = if method == http::Method::POST
                        && (path.contains("upload") || path.ends_with("/upload"))
                    {
                        let json = format!(
                            "{{\"status\":\"ok\",\"pipe\":\"client_stream_h3\",\"received_bytes\":{}}}\n",
                            req_event.request.body.len()
                        );
                        ("application/json", Body::Bytes(Bytes::from(json)))
                    } else if method == http::Method::POST
                        && (path.contains("duplex") || path.contains("echo"))
                    {
                        ("application/octet-stream", req_event.request.body)
                    } else if path.contains("stream") || path.contains("sse") {
                        if path.ends_with("sse-ping") || path.ends_with("sse") {
                            ("text/event-stream", Body::Bytes(sse_bytes.clone()))
                        } else if path.ends_with("64kb") {
                            ("application/octet-stream", Body::Bytes(payload_64kb.clone()))
                        } else {
                            ("application/octet-stream", Body::Bytes(payload_10mb.clone()))
                        }
                    } else if path.ends_with("12kb") {
                        ("application/json", Body::Bytes(payload_12kb.clone()))
                    } else if path.ends_with("1mb") {
                        ("application/octet-stream", Body::Bytes(payload_1mb.clone()))
                    } else {
                        ("text/plain", Body::Bytes(pong_bytes.clone()))
                    };

                    let mut headers = HeaderWorkspace::empty(1);
                    headers.insert(http::header::CONTENT_TYPE, content_type.parse().unwrap());
                    let resp = L7Response::new(StatusCode::OK, Version::HTTP_3, headers, body);

                    if let Ok(out_pkts) = engine.send_response(now, req_event.handle, req_event.stream_id, &resp) {
                        for out in out_pkts {
                            let _ = socket.send_to(&out.payload, peer_addr(out.peer_ip, out.peer_port_be)).await;
                        }
                    }
                }
            }
            _ = ticker.tick() => {
                let out_pkts = engine.handle_timeouts(Instant::now());
                for out in out_pkts {
                    let _ = socket.send_to(&out.payload, peer_addr(out.peer_ip, out.peer_port_be)).await;
                }
            }
        }
    }
}
