pub use crate::headers::sanitize_headers;
use velda_core::L7Request;

#[inline]
pub fn strip_port(host: &str) -> &str {
    if let Some(stripped) = host.strip_prefix('[')
        && let Some(end_bracket) = stripped.find(']')
    {
        return &stripped[..end_bracket];
    }

    if let Some(colon_idx) = host.rfind(':') {
        if host[..colon_idx].contains(':') {
            host
        } else {
            &host[..colon_idx]
        }
    } else {
        host
    }
}

#[inline]
pub fn resolve_sni<'a>(
    req: &'a L7Request,
    target_ip: u128,
    explicit_sni: Option<&'a str>,
) -> std::borrow::Cow<'a, str> {
    if let Some(sni) = explicit_sni.filter(|s| !s.trim().is_empty()) {
        return std::borrow::Cow::Borrowed(sni.trim());
    }
    if let Some(host) = req.uri.host() {
        return std::borrow::Cow::Borrowed(host);
    }

    if let Some(host_hdr) = req
        .headers
        .get(http::header::HOST)
        .and_then(|v| v.to_str().ok())
    {
        return std::borrow::Cow::Borrowed(strip_port(host_hdr));
    }

    let (buf, len) = velda_core::lut::ip::format_ip_bytes(target_ip);
    std::borrow::Cow::Owned(String::from_utf8_lossy(&buf[..len]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    #[test]
    fn test_strip_port() {
        assert_eq!(strip_port("example.com"), "example.com");
        assert_eq!(strip_port("example.com:8443"), "example.com");
        assert_eq!(strip_port("192.168.1.100"), "192.168.1.100");
        assert_eq!(strip_port("192.168.1.100:443"), "192.168.1.100");
        assert_eq!(strip_port("[::1]:8443"), "::1");
        assert_eq!(strip_port("[2001:db8::1]:443"), "2001:db8::1");
        assert_eq!(strip_port("::1"), "::1");
    }

    #[test]
    fn test_resolve_sni_precedence() {
        let target_ip = velda_core::lut::ip::v4_to_u128(0x0A00_0001);

        let req1 = L7Request::new(
            Method::GET,
            "https://uri-host.internal/api".parse::<Uri>().unwrap(),
            Version::HTTP_3,
            {
                let mut h = HeaderWorkspace::empty(2);
                h.insert(http::header::HOST, "header-host.com:8443".parse().unwrap());
                h
            },
            Body::Empty,
        );
        assert_eq!(
            resolve_sni(&req1, target_ip, Some("explicit-backend.internal")),
            "explicit-backend.internal"
        );

        assert_eq!(resolve_sni(&req1, target_ip, None), "uri-host.internal");

        let req2 = L7Request::new(
            Method::GET,
            "/api/v1/orders".parse::<Uri>().unwrap(),
            Version::HTTP_3,
            {
                let mut h = HeaderWorkspace::empty(2);
                h.insert(
                    http::header::HOST,
                    "my-service.internal:9443".parse().unwrap(),
                );
                h
            },
            Body::Empty,
        );
        assert_eq!(resolve_sni(&req2, target_ip, None), "my-service.internal");

        let req3 = L7Request::new(
            Method::GET,
            "/health".parse::<Uri>().unwrap(),
            Version::HTTP_3,
            HeaderWorkspace::empty(0),
            Body::Empty,
        );
        assert_eq!(resolve_sni(&req3, target_ip, None), "10.0.0.1");
    }
}
