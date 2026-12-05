use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use velda_core::InternalStatus;

#[derive(Debug)]
pub enum UpstreamOutcome {
    NoEndpointsAvailable(Arc<str>),
    ConnectionFailed {
        ip: u128,
        port_be: u16,
        reason: String,
    },
    AcquisitionTimeout(Duration),
    DnsResolutionFailed {
        host: String,
        reason: String,
    },
    InvalidConfig(String),
    Tls {
        sni: String,
        reason: String,
    },
    Protocol(String),
    Io(std::io::Error),
}

impl UpstreamOutcome {
    #[inline]
    pub fn internal_status(&self) -> InternalStatus {
        match self {
            Self::NoEndpointsAvailable(_) => InternalStatus::ServiceUnavailable,
            Self::AcquisitionTimeout(_) => InternalStatus::UpstreamTimeout,
            Self::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                InternalStatus::UpstreamTimeout
            }
            Self::InvalidConfig(_) => InternalStatus::InternalError,
            Self::ConnectionFailed { .. }
            | Self::DnsResolutionFailed { .. }
            | Self::Tls { .. }
            | Self::Protocol(_)
            | Self::Io(_) => InternalStatus::UpstreamError,
        }
    }
}

impl fmt::Display for UpstreamOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoEndpointsAvailable(id) => {
                write!(f, "no usable endpoints available for upstream '{id}'")
            }
            Self::ConnectionFailed {
                ip,
                port_be,
                reason,
            } => {
                write!(
                    f,
                    "failed to connect to backend endpoint ({ip:#x}, port_be={port_be}): {reason}"
                )
            }
            Self::AcquisitionTimeout(d) => {
                write!(f, "connection acquisition timed out after {d:?}")
            }
            Self::DnsResolutionFailed { host, reason } => {
                write!(f, "DNS resolution failed for host '{host}': {reason}")
            }
            Self::InvalidConfig(msg) => write!(f, "invalid upstream configuration: {msg}"),
            Self::Tls { sni, reason } => {
                write!(f, "upstream TLS handshake failed for '{sni}': {reason}")
            }
            Self::Protocol(msg) => write!(f, "upstream protocol outcome: {msg}"),
            Self::Io(e) => write!(f, "upstream I/O outcome: {e}"),
        }
    }
}
