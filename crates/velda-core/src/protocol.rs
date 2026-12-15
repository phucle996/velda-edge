use std::fmt;

use serde::{Deserialize, Serialize};

use crate::l4::request::TransportProtocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProtocolFamily {
    Raw,
    Http,
    Grpc,
    Etp,
    Ai,
}

impl ProtocolFamily {
    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Http => "http",
            Self::Grpc => "grpc",
            Self::Etp => "etp",
            Self::Ai => "ai",
        }
    }

    #[inline]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "raw" | "l4" | "tcp" | "udp" => Some(Self::Raw),
            "http" | "http1" | "http2" | "http3" => Some(Self::Http),
            "grpc" | "grpc_h3" => Some(Self::Grpc),
            "etp" => Some(Self::Etp),
            "ai" | "ai_h3" => Some(Self::Ai),
            _ => None,
        }
    }

    #[inline]
    pub const fn alpn_protocols(
        &self,
        transport: TransportProtocol,
        tls_enabled: bool,
    ) -> &'static [&'static str] {
        if !tls_enabled {
            return &[];
        }

        match (self, transport) {
            (Self::Http, TransportProtocol::Tcp) => &["h2", "http/1.1"],
            (Self::Http, TransportProtocol::Udp) => &["h3"],
            (Self::Grpc, TransportProtocol::Tcp) => &["h2"],
            (Self::Grpc, TransportProtocol::Udp) => &["grpc-quic", "h3"],
            (Self::Raw, _) => &[],
            (Self::Etp, _) => &["velda-etp/1"],
            (Self::Ai, TransportProtocol::Tcp) => &["http/1.1"],
            (Self::Ai, TransportProtocol::Udp) => &[],
        }
    }

    #[inline]
    pub fn matches_alpn(&self, alpn: &str) -> bool {
        match self {
            Self::Http => matches!(alpn, "h2" | "http/1.1" | "h3"),
            Self::Grpc => matches!(alpn, "h2" | "grpc-quic" | "h3"),
            Self::Raw => false,
            Self::Etp => alpn == "velda-etp/1",
            Self::Ai => alpn == "http/1.1",
        }
    }
}

impl fmt::Display for ProtocolFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpn_protocols() {
        let http = ProtocolFamily::Http;
        assert_eq!(
            http.alpn_protocols(TransportProtocol::Tcp, true),
            &["h2", "http/1.1"]
        );
        assert_eq!(http.alpn_protocols(TransportProtocol::Udp, true), &["h3"]);
        assert!(
            http.alpn_protocols(TransportProtocol::Tcp, false)
                .is_empty()
        );
        assert!(http.matches_alpn("h2"));
        assert!(http.matches_alpn("http/1.1"));
        assert!(http.matches_alpn("h3"));
        assert!(!http.matches_alpn("grpc-quic"));

        let grpc = ProtocolFamily::Grpc;
        assert_eq!(grpc.alpn_protocols(TransportProtocol::Tcp, true), &["h2"]);
        assert_eq!(
            grpc.alpn_protocols(TransportProtocol::Udp, true),
            &["grpc-quic", "h3"]
        );
        assert!(grpc.matches_alpn("h2"));
        assert!(grpc.matches_alpn("grpc-quic"));
        assert!(!grpc.matches_alpn("http/1.1"));

        let raw = ProtocolFamily::Raw;
        assert!(raw.alpn_protocols(TransportProtocol::Tcp, true).is_empty());
        assert!(!raw.matches_alpn("h2"));
    }

    #[test]
    fn parse_family() {
        assert_eq!(ProtocolFamily::parse("http"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("http1"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("http2"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("grpc"), Some(ProtocolFamily::Grpc));
        assert_eq!(ProtocolFamily::parse("raw"), Some(ProtocolFamily::Raw));
        assert_eq!(ProtocolFamily::parse("unknown"), None);
    }
}
