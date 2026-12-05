use http::Uri;
use velda_core::HeaderWorkspace;

#[inline]
pub fn extract_authority<'a>(headers: &'a HeaderWorkspace, uri: &'a Uri) -> Option<&'a str> {
    if crate::wire::grpc_has_bit(headers.proto_mask(), crate::wire::GRPC_BIT_HOST)
        && let Some(h) = headers
            .get_prehashed(&crate::wire::GRPC_KEY_HOST)
            .and_then(|v| v.to_str().ok())
    {
        return Some(h);
    }
    uri.authority().map(|a| a.as_str()).or_else(|| uri.host())
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header::HeaderValue;

    #[test]
    fn test_extract_authority_precedence() {
        let mut ws = HeaderWorkspace::empty(2);
        ws.insert(
            http::header::HOST,
            HeaderValue::from_static("udp-grpc.internal"),
        );
        let uri: Uri = "https://uri.example.com/pkg.Svc/Call".parse().unwrap();
        assert_eq!(extract_authority(&ws, &uri), Some("udp-grpc.internal"));

        let empty = HeaderWorkspace::empty(0);
        assert_eq!(extract_authority(&empty, &uri), Some("uri.example.com"));
    }
}
