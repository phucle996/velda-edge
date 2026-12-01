//! Upstream HTTP/1.1 Header Sanitization and Hop-by-Hop Stripping.
//!
//! Enforces:
//! - RFC 9112 Section 7.6.1 hop-by-hop header removal.

use http::header::HeaderName;
use velda_core::HeaderWorkspace;

use crate::simd::{H1_BIT_CONNECTION, H1_HOP_BY_HOP_MASK, H1_KEY_CONNECTION, h1_is_indexed};

/// Standard hop-by-hop headers that must be stripped by intermediaries (RFC 9112 Section 7.6.1).
pub const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "trailers",
    "transfer-encoding",
    "upgrade",
];

static KEEP_ALIVE: HeaderName = HeaderName::from_static("keep-alive");
static PROXY_CONNECTION: HeaderName = HeaderName::from_static("proxy-connection");
static TRAILERS: HeaderName = HeaderName::from_static("trailers");

#[inline(always)]
fn is_hop_by_hop(name: &HeaderName) -> bool {
    // Fast O(1) integer length branch: Hop-by-hop headers only exist at specific byte lengths:
    // 2 (te), 7 (upgrade, trailer), 8 (trailers), 10 (connection, keep-alive), 16 (proxy-connection),
    // 17 (transfer-encoding), 18 (proxy-authenticate), 19 (proxy-authorization).
    // All other lengths (e.g. host: 4, accept: 6, content-type: 12, authorization: 13,
    // content-length: 14, x-user-id: 9, x-forwarded-for: 15) immediately bail out via a single CPU branch!
    match name.as_str().len() {
        2 => name == http::header::TE,
        7 => name == http::header::UPGRADE || name == http::header::TRAILER,
        8 => name == TRAILERS,
        10 => name == http::header::CONNECTION || name == KEEP_ALIVE,
        16 => name == PROXY_CONNECTION,
        17 => name == http::header::TRANSFER_ENCODING,
        18 => name == http::header::PROXY_AUTHENTICATE,
        19 => name == http::header::PROXY_AUTHORIZATION,
        _ => false,
    }
}

/// Strips RFC 9112 hop-by-hop headers and any header nominated in the `Connection` header value.
#[inline]
pub fn sanitize_headers(headers: &mut HeaderWorkspace) {
    if headers.is_empty() {
        return;
    }
    let mask = headers.proto_mask();
    let indexed = h1_is_indexed(mask);
    if indexed && (mask & H1_HOP_BY_HOP_MASK) == 0 {
        return;
    }

    let mut custom_stack: [Option<HeaderName>; 16] = [const { None }; 16];
    let mut custom_count = 0usize;
    let mut custom_heap: Option<Vec<HeaderName>> = None;

    // Iterate across all Connection header entries only when present (RFC 9110 Section 7.6.1).
    if !indexed || (mask & H1_BIT_CONNECTION) != 0 {
        for conn in headers.get_all_prehashed(&H1_KEY_CONNECTION) {
            if let Ok(conn_str) = conn.to_str() {
                for part in conn_str.split(',') {
                    let trimmed = part.trim();
                    if trimmed.is_empty()
                        || trimmed.eq_ignore_ascii_case("keep-alive")
                        || trimmed.eq_ignore_ascii_case("close")
                        || trimmed.eq_ignore_ascii_case("upgrade")
                    {
                        continue;
                    }
                    if let Ok(name) = HeaderName::from_bytes(trimmed.as_bytes()) {
                        if custom_count < custom_stack.len() {
                            custom_stack[custom_count] = Some(name);
                            custom_count += 1;
                        } else {
                            custom_heap.get_or_insert_with(Vec::new).push(name);
                        }
                    }
                }
            }
        }
    }

    // Single-pass in-place compaction (zero temporary clone/remove roundtrips).
    let custom_slice = &custom_stack[..custom_count];
    headers.retain(|name, _| {
        if is_hop_by_hop(name) {
            return false;
        }
        for c in custom_slice.iter().flatten() {
            if name == c {
                return false;
            }
        }
        if let Some(ref heap) = custom_heap
            && heap.iter().any(|c| c == name)
        {
            return false;
        }
        true
    });
    headers.clear_proto_mask_bits(H1_HOP_BY_HOP_MASK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_headers() {
        let mut headers = HeaderWorkspace::empty(8);
        headers.insert(http::header::CONNECTION, "x-foo, close".parse().unwrap());
        headers.insert(http::header::UPGRADE, "websocket".parse().unwrap());
        headers.insert(HeaderName::from_static("x-foo"), "bar".parse().unwrap());
        headers.insert(http::header::HOST, "example.com".parse().unwrap());

        sanitize_headers(&mut headers);

        assert!(!headers.contains_key(http::header::CONNECTION));
        assert!(!headers.contains_key(http::header::UPGRADE));
        assert!(!headers.contains_key("x-foo"));
        assert!(headers.contains_key(http::header::HOST));
    }

    #[test]
    fn test_sanitize_all_10_hop_by_hop_headers() {
        let mut headers = HeaderWorkspace::empty(16);
        for &name in HOP_BY_HOP {
            headers.insert(
                HeaderName::from_static(name),
                http::HeaderValue::from_static("1"),
            );
        }
        headers.insert(
            http::header::HOST,
            http::HeaderValue::from_static("example.com"),
        );

        sanitize_headers(&mut headers);

        for &name in HOP_BY_HOP {
            assert!(
                !headers.contains_key(name),
                "hop-by-hop header {name} must be stripped"
            );
        }
        assert!(headers.contains_key(http::header::HOST));
    }
}
