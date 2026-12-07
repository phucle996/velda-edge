use std::fmt;

use velda_core::Reason;

#[derive(Debug)]
pub enum GrpcOutcome {
    Io(std::io::Error),
    Http(http::Error),
    Transport {
        refused_or_goaway: bool,
        detail: String,
    },
    Protocol(String),
    Tls(String),
    PayloadTooLarge(usize),
    Timeout,
    Internal(String),
}

impl GrpcOutcome {
    #[inline]
    pub fn from_http2(e: velda_http2::Http2Outcome) -> Self {
        match e {
            velda_http2::Http2Outcome::Io(io) => Self::Io(io),
            velda_http2::Http2Outcome::PayloadTooLarge(n) => Self::PayloadTooLarge(n),
            velda_http2::Http2Outcome::Tls(msg) => Self::Tls(msg),
            other => Self::Transport {
                refused_or_goaway: other.is_refused_or_goaway(),
                detail: other.to_string(),
            },
        }
    }

    pub fn is_stale_or_refused(&self) -> bool {
        match self {
            Self::Transport {
                refused_or_goaway, ..
            } => *refused_or_goaway,
            Self::Io(e) => matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::NotConnected
            ),
            Self::Protocol(msg) => msg.contains("connection closed"),
            _ => false,
        }
    }

    #[inline]
    pub fn reason(&self) -> Reason {
        match self {
            Self::PayloadTooLarge(_) => Reason::PayloadTooLarge,
            Self::Timeout => Reason::UpstreamTimeout,
            Self::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => Reason::UpstreamTimeout,
            Self::Http(_) | Self::Protocol(_) => Reason::BadRequest,
            Self::Internal(_) => Reason::InternalError,
            Self::Io(_) | Self::Tls(_) | Self::Transport { .. } => Reason::UpstreamError,
        }
    }
}

impl fmt::Display for GrpcOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O outcome: {e}"),
            Self::Http(e) => write!(f, "HTTP construction outcome: {e}"),
            Self::Transport { detail, .. } => write!(f, "gRPC transport outcome: {detail}"),
            Self::Protocol(msg) => write!(f, "gRPC protocol outcome: {msg}"),
            Self::Tls(msg) => write!(f, "Upstream TLS outcome: {msg}"),
            Self::PayloadTooLarge(n) => {
                write!(f, "Payload too large: {n} bytes exceeds max_body_size")
            }
            Self::Timeout => write!(f, "Operation timed out"),
            Self::Internal(msg) => write!(f, "Internal gRPC outcome: {msg}"),
        }
    }
}
