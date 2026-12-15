#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtocolFamily {
    Raw,
    Http,
    GrpcTcp,
    GrpcUdp,
    Etp,
    Ai,
}

impl ProtocolFamily {
    #[inline]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "raw" | "l4" | "tcp" | "udp" => Some(Self::Raw),
            "http" | "http1" | "http2" | "http3" => Some(Self::Http),
            "grpc" => Some(Self::GrpcTcp),
            "grpc_h3" => Some(Self::GrpcUdp),
            "etp" => Some(Self::Etp),
            "ai" | "ai_h3" => Some(Self::Ai),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_family() {
        assert_eq!(ProtocolFamily::parse("http"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("http1"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("http2"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("http3"), Some(ProtocolFamily::Http));
        assert_eq!(ProtocolFamily::parse("grpc"), Some(ProtocolFamily::GrpcTcp));
        assert_eq!(
            ProtocolFamily::parse("grpc_h3"),
            Some(ProtocolFamily::GrpcUdp)
        );
        assert_eq!(ProtocolFamily::parse("raw"), Some(ProtocolFamily::Raw));
        assert_eq!(ProtocolFamily::parse("tcp"), Some(ProtocolFamily::Raw));
        assert_eq!(ProtocolFamily::parse("udp"), Some(ProtocolFamily::Raw));
        assert_eq!(ProtocolFamily::parse("etp"), Some(ProtocolFamily::Etp));
        assert_eq!(ProtocolFamily::parse("ai"), Some(ProtocolFamily::Ai));
        assert_eq!(ProtocolFamily::parse("ai_h3"), Some(ProtocolFamily::Ai));
        assert_eq!(ProtocolFamily::parse("unknown"), None);
    }
}
