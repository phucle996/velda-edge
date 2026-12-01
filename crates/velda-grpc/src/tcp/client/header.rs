//! Upstream gRPC Client Header Processing and RFC 9113 Sanitization over TCP.
//!
//! Operates directly on [`velda_core::HeaderWorkspace`] with zero `HeaderMap` allocations.

use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use velda_core::HeaderWorkspace;

use crate::wire::GrpcWire;

/// Hop-by-hop headers prohibited in upstream gRPC HTTP/2 client requests per RFC 9113.
pub const HOP_BY_HOP: [HeaderName; 5] = [
    http::header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    http::header::TRANSFER_ENCODING,
    http::header::UPGRADE,
];

/// Sanitizes an outbound upstream gRPC [`HeaderWorkspace`] according to RFC 9113 Section 8.2.2.
#[inline]
pub fn sanitize_headers(headers: &mut HeaderWorkspace) {
    if headers.is_empty() {
        return;
    }
    let mask = headers.proto_mask();
    if (velda_http2::headers::h2_is_indexed(mask)
        && (mask & velda_http2::headers::H2_DISALLOWED_MASK) == 0)
        || (crate::wire::grpc_is_indexed(mask) && (mask & crate::wire::GRPC_DISALLOWED_MASK) == 0)
    {
        return;
    }
    headers.retain(|name, val| !crate::wire::is_disallowed_hop_by_hop_header(name, val));
    headers.clear_proto_mask_bits(
        velda_http2::headers::H2_DISALLOWED_MASK | crate::wire::GRPC_DISALLOWED_MASK,
    );
}

/// Constructs a canonical baseline gRPC upstream client [`HeaderWorkspace`].
pub fn build_headers(authority: Option<&str>) -> HeaderWorkspace {
    let mut headers = HeaderWorkspace::empty(4);
    headers.insert(CONTENT_TYPE, GrpcWire::CONTENT_TYPE_VALUE);
    headers.insert(http::header::TE, HeaderValue::from_static("trailers"));

    if let Some(auth) = authority
        && let Ok(v) = auth.parse()
    {
        headers.insert(http::header::HOST, v);
    }

    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_grpc_client_headers() {
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(http::header::CONNECTION, HeaderValue::from_static("close"));
        headers.insert(
            HeaderName::from_static("keep-alive"),
            HeaderValue::from_static("timeout=5"),
        );
        headers.insert(CONTENT_TYPE, GrpcWire::CONTENT_TYPE_VALUE);

        sanitize_headers(&mut headers);

        assert!(headers.get(http::header::CONNECTION).is_none());
        assert!(headers.get("keep-alive").is_none());
        assert_eq!(headers.get(CONTENT_TYPE).unwrap(), "application/grpc");
    }

    #[test]
    fn test_build_grpc_client_headers() {
        let headers = build_headers(Some("backend.internal:50051"));
        assert_eq!(headers.get(CONTENT_TYPE).unwrap(), "application/grpc");
        assert_eq!(headers.get(http::header::TE).unwrap(), "trailers");
        assert_eq!(
            headers.get(http::header::HOST).unwrap(),
            "backend.internal:50051"
        );
    }
}
