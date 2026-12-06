use thiserror::Error;
use velda_sock::{SockError, format_raw_addr};
use velda_xdp::XdpError;

#[derive(Debug, Error)]
pub enum IngressError {
    #[error("socket error: {0}")]
    Sock(#[from] SockError),

    #[error("xdp error: {0}")]
    Xdp(#[from] XdpError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("failed to bind to address {}: {source}", format_raw_addr(*ip, *port_be))]
    Bind {
        ip: u128,
        port_be: u16,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to accept incoming connection: {0}")]
    Accept(std::io::Error),

    #[error("failed to connect to target {}: {source}", format_raw_addr(*ip, *port_be))]
    Connect {
        ip: u128,
        port_be: u16,
        #[source]
        source: std::io::Error,
    },

    #[error("bidirectional forwarding error: {0}")]
    Forward(std::io::Error),

    #[error("connection closed unexpectedly")]
    Closed,
}

pub type Result<T> = std::result::Result<T, IngressError>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as IoError, ErrorKind as IoErrorKind};

    #[test]
    fn display() {
        assert_eq!(
            IngressError::Closed.to_string(),
            "connection closed unexpectedly"
        );

        let ip = velda_core::lut::ip::v4_to_u128(u32::from_be_bytes([127, 0, 0, 1]));
        let port_be = 9090u16.to_be();
        let bind_err = IngressError::Bind {
            ip,
            port_be,
            source: IoError::new(IoErrorKind::AddrInUse, "address in use"),
        };
        assert!(bind_err.to_string().contains("127.0.0.1:9090"));

        let conn_err = IngressError::Connect {
            ip,
            port_be,
            source: IoError::new(IoErrorKind::ConnectionRefused, "refused"),
        };
        assert!(conn_err.to_string().contains("127.0.0.1:9090"));
    }
}
