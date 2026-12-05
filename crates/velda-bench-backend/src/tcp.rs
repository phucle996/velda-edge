use std::net::SocketAddr;
use tokio::net::TcpListener;

pub(crate) async fn run(addr: SocketAddr) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let listener = TcpListener::bind(addr).await?;
    tracing::info!(addr = %addr, "L4 Raw TCP Echo Server listening");

    loop {
        let (mut socket, peer) = match listener.accept().await {
            Ok(res) => res,
            Err(e) => {
                tracing::warn!(error = %e, "TCP accept error");
                continue;
            }
        };

        let _ = socket.set_nodelay(true);

        tokio::spawn(async move {
            let (mut reader, mut writer) = socket.split();
            match tokio::io::copy(&mut reader, &mut writer).await {
                Ok(bytes) => tracing::debug!(peer = %peer, bytes, "L4 TCP connection closed"),
                Err(e) => tracing::debug!(peer = %peer, error = %e, "L4 TCP connection error"),
            }
        });
    }
}
