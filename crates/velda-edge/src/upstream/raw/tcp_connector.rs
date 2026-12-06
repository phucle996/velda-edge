use std::time::Duration;
use tokio::net::TcpStream;

#[inline]
pub(super) async fn connect_tcp_stream(
    target_ip: u128,
    target_port_be: u16,
    timeout: Duration,
) -> Result<TcpStream, std::io::Error> {
    velda_sock::connect::connect_tcp_u128(target_ip, target_port_be, timeout).await
}
