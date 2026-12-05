use std::net::SocketAddr;
use tokio::net::UdpSocket;

pub(crate) async fn run(addr: SocketAddr) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let socket = UdpSocket::bind(addr).await?;
    tracing::info!(addr = %addr, "L4 Raw UDP Echo Server listening");

    let mut buf = vec![0u8; 65536];

    loop {
        let (len, peer) = match socket.recv_from(&mut buf).await {
            Ok(res) => res,
            Err(e) => {
                tracing::warn!(error = %e, "UDP recv_from error");
                continue;
            }
        };

        if let Err(e) = socket.send_to(&buf[..len], peer).await {
            tracing::warn!(peer = %peer, error = %e, "Failed echoing UDP datagram to client");
        }
    }
}
