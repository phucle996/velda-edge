#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Tcp,
    Udp,
    Http,
    Http3,
    GrpcH2,
    GrpcH3,
    Etp,
    Ai,
}

impl Protocol {
    #[inline]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tcp" => Some(Self::Tcp),
            "udp" => Some(Self::Udp),
            "http" | "http1" | "http2" => Some(Self::Http),
            "http3" => Some(Self::Http3),
            "grpc_h2" => Some(Self::GrpcH2),
            "grpc_h3" => Some(Self::GrpcH3),
            "etp" => Some(Self::Etp),
            "ai" => Some(Self::Ai),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_protocol() {
        assert_eq!(Protocol::parse("tcp"), Some(Protocol::Tcp));
        assert_eq!(Protocol::parse("udp"), Some(Protocol::Udp));
        assert_eq!(Protocol::parse("http"), Some(Protocol::Http));
        assert_eq!(Protocol::parse("http1"), Some(Protocol::Http));
        assert_eq!(Protocol::parse("http2"), Some(Protocol::Http));
        assert_eq!(Protocol::parse("http3"), Some(Protocol::Http3));
        assert_eq!(Protocol::parse("grpc_h2"), Some(Protocol::GrpcH2));
        assert_eq!(Protocol::parse("grpc_h3"), Some(Protocol::GrpcH3));
        assert_eq!(Protocol::parse("etp"), Some(Protocol::Etp));
        assert_eq!(Protocol::parse("ai"), Some(Protocol::Ai));
        assert_eq!(Protocol::parse("raw"), None);
        assert_eq!(Protocol::parse("grpc"), None);
        assert_eq!(Protocol::parse("ai_h3"), None);
        assert_eq!(Protocol::parse("unknown"), None);
    }
}
