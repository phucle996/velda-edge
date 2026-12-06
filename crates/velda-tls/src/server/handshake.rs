use std::borrow::Cow;

use rustls::pki_types::CertificateDer;
use tokio_rustls::server::TlsStream;

#[inline]
pub fn normalize_alpn_bytes(bytes: &[u8]) -> Cow<'static, str> {
    match bytes {
        b"h2" => Cow::Borrowed("h2"),
        b"http/1.1" => Cow::Borrowed("http/1.1"),
        b"http/1.0" => Cow::Borrowed("http/1.0"),
        b"h3" => Cow::Borrowed("h3"),
        b"h3-29" => Cow::Borrowed("h3-29"),
        b"h3-34" => Cow::Borrowed("h3-34"),
        b"mqtt" => Cow::Borrowed("mqtt"),
        other => Cow::Owned(String::from_utf8_lossy(other).into_owned()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsHandshakeInfo {
    pub alpn: Option<Cow<'static, str>>,
    pub sni: Option<String>,
    pub peer_certs: Option<Vec<CertificateDer<'static>>>,
}

#[inline]
pub fn extract_alpn<IO>(stream: &TlsStream<IO>) -> Option<Cow<'static, str>> {
    let (_, server_conn) = stream.get_ref();
    server_conn.alpn_protocol().map(normalize_alpn_bytes)
}

pub fn extract_handshake_info<IO>(stream: &TlsStream<IO>) -> TlsHandshakeInfo {
    let (_, server_conn) = stream.get_ref();
    TlsHandshakeInfo {
        alpn: server_conn.alpn_protocol().map(normalize_alpn_bytes),
        sni: server_conn.server_name().map(str::to_string),
        peer_certs: server_conn.peer_certificates().map(|certs| certs.to_vec()),
    }
}

#[inline]
pub fn is_protocol_alpn_compatible(alpn: Option<&str>, protocol: &str) -> bool {
    let Some(alpn) = alpn else {
        return protocol.eq_ignore_ascii_case("http1");
    };

    match protocol.as_bytes() {
        b"http1" | b"HTTP1" | b"Http1" => {
            alpn.eq_ignore_ascii_case("http/1.1") || alpn.eq_ignore_ascii_case("http/1.0")
        }
        b"http2" | b"HTTP2" | b"Http2" | b"grpc" | b"GRPC" | b"Grpc" => {
            alpn.eq_ignore_ascii_case("h2")
        }
        b"http3" | b"HTTP3" | b"Http3" => {
            alpn.eq_ignore_ascii_case("h3")
                || alpn.eq_ignore_ascii_case("h3-29")
                || alpn.eq_ignore_ascii_case("h3-34")
        }
        b"mqtt" | b"MQTT" | b"Mqtt" => alpn.eq_ignore_ascii_case("mqtt"),
        _ => false,
    }
}

#[inline]
pub fn is_alpn_compatible(negotiated: &str, acceptable: &[&str]) -> bool {
    acceptable
        .iter()
        .any(|&candidate| negotiated.eq_ignore_ascii_case(candidate))
}

impl TlsHandshakeInfo {
    #[inline]
    pub fn matches_protocol(&self, protocol: &str) -> bool {
        is_protocol_alpn_compatible(self.alpn.as_deref(), protocol)
    }

    #[inline]
    pub fn matches_alpn(&self, acceptable: &[&str]) -> bool {
        self.alpn
            .as_deref()
            .is_some_and(|actual| is_alpn_compatible(actual, acceptable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpn_matching() {
        assert!(is_alpn_compatible("h2", &["h2"]));
        assert!(is_alpn_compatible("H2", &["h2"]));
        assert!(is_alpn_compatible("HTTP/1.0", &["http/1.1", "http/1.0"]));
        assert!(!is_alpn_compatible("h2", &["http/1.1", "http/1.0"]));

        let info_h2 = TlsHandshakeInfo {
            alpn: Some("h2".into()),
            sni: None,
            peer_certs: None,
        };
        assert!(info_h2.matches_alpn(&["h2"]));
        assert!(!info_h2.matches_alpn(&["http/1.1"]));
        assert!(info_h2.matches_protocol("grpc"));
        assert!(info_h2.matches_protocol("http2"));
        assert!(!info_h2.matches_protocol("http1"));

        let info_none = TlsHandshakeInfo {
            alpn: None,
            sni: None,
            peer_certs: None,
        };
        assert!(!info_none.matches_alpn(&["h2"]));
        assert!(info_none.matches_protocol("http1"));
    }

    #[test]
    fn protocol_alpn_compatibility() {
        assert!(is_protocol_alpn_compatible(Some("http/1.1"), "http1"));
        assert!(is_protocol_alpn_compatible(Some("HTTP/1.1"), "http1"));
        assert!(is_protocol_alpn_compatible(Some("http/1.0"), "http1"));
        assert!(is_protocol_alpn_compatible(None, "http1"));
        assert!(!is_protocol_alpn_compatible(Some("h2"), "http1"));

        assert!(is_protocol_alpn_compatible(Some("h2"), "http2"));
        assert!(!is_protocol_alpn_compatible(Some("http/1.1"), "http2"));
        assert!(!is_protocol_alpn_compatible(None, "http2"));

        assert!(is_protocol_alpn_compatible(Some("h2"), "grpc"));
        assert!(!is_protocol_alpn_compatible(Some("http/1.1"), "grpc"));
        assert!(!is_protocol_alpn_compatible(None, "grpc"));

        assert!(is_protocol_alpn_compatible(Some("h3"), "http3"));
        assert!(is_protocol_alpn_compatible(Some("h3-29"), "http3"));
        assert!(is_protocol_alpn_compatible(Some("h3-34"), "http3"));
        assert!(!is_protocol_alpn_compatible(Some("h2"), "http3"));

        assert!(is_protocol_alpn_compatible(Some("mqtt"), "mqtt"));
        assert!(!is_protocol_alpn_compatible(Some("h2"), "mqtt"));
        assert!(!is_protocol_alpn_compatible(Some("h2"), "unknown"));
    }
}
