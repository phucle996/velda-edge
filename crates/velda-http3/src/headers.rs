//! HTTP/3 header sanitization and validation per RFC 9114 Section 4.2.
//!
//! Enforces HTTP/3 protocol invariants:
//! - Prohibits connection-specific headers (`Connection`, `Keep-Alive`, `Proxy-Connection`,
//!   `Transfer-Encoding`, `Upgrade`).
//! - Validates `TE` header: if present, MUST only contain `"trailers"`.

use http::header::HeaderName;
use velda_core::HeaderKey;
use velda_core::HeaderWorkspace;
use velda_core::buffer::header::PROTO_MASK_INDEXED;

// Protocol-local HTTP/3 presence bits stored in `HeaderWorkspace::proto_mask`.
// Top 3 bits [31:29] encode `(indexed=1 | proto_id=10)` so HTTP/3 never aliases H1/H2/gRPC bits.
pub const H3_PROTO_TAG_MASK: u32 = 0xE000_0000;
pub const H3_BIT_INDEXED: u32 = PROTO_MASK_INDEXED | (2 << 29);
pub const H3_BIT_HOST: u32 = 1 << 0;
pub const H3_BIT_CONNECTION: u32 = 1 << 1;
pub const H3_BIT_KEEP_ALIVE: u32 = 1 << 2;
pub const H3_BIT_PROXY_CONNECTION: u32 = 1 << 3;
pub const H3_BIT_TRANSFER_ENCODING: u32 = 1 << 4;
pub const H3_BIT_UPGRADE: u32 = 1 << 5;
pub const H3_BIT_TE: u32 = 1 << 6;
pub const H3_BIT_CONTENT_LENGTH: u32 = 1 << 7;
pub const H3_BIT_CONTENT_TYPE: u32 = 1 << 8;
pub const H3_BIT_USER_AGENT: u32 = 1 << 9;
pub const H3_BIT_ACCEPT: u32 = 1 << 10;
pub const H3_BIT_X_REQUEST_ID: u32 = 1 << 11;

pub const H3_DISALLOWED_MASK: u32 = H3_BIT_CONNECTION
    | H3_BIT_KEEP_ALIVE
    | H3_BIT_PROXY_CONNECTION
    | H3_BIT_TRANSFER_ENCODING
    | H3_BIT_UPGRADE
    | H3_BIT_TE;

pub const H3_KEY_HOST: HeaderKey = HeaderKey::from_static("host");
pub const H3_KEY_CONTENT_LENGTH: HeaderKey = HeaderKey::from_static("content-length");
pub const H3_KEY_TRANSFER_ENCODING: HeaderKey = HeaderKey::from_static("transfer-encoding");
pub const H3_KEY_CONTENT_TYPE: HeaderKey = HeaderKey::from_static("content-type");
pub const H3_KEY_USER_AGENT: HeaderKey = HeaderKey::from_static("user-agent");
pub const H3_KEY_ACCEPT: HeaderKey = HeaderKey::from_static("accept");
pub const H3_KEY_X_REQUEST_ID: HeaderKey = HeaderKey::from_static("x-request-id");

#[inline(always)]
pub const fn h3_is_indexed(mask: u32) -> bool {
    (mask & H3_PROTO_TAG_MASK) == H3_BIT_INDEXED
}

#[inline(always)]
pub const fn h3_has_bit(mask: u32, bit: u32) -> bool {
    !h3_is_indexed(mask) || (mask & bit) != 0
}

#[inline(always)]
const fn eq_ignore_ascii_case_const(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i].to_ascii_lowercase() != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Maps a header name byte slice to its protocol-local `H3_BIT_*` flag (`0` if not tracked).
#[inline(always)]
pub const fn h3_bit_for_name_bytes(name: &[u8]) -> u32 {
    match name.len() {
        2 if eq_ignore_ascii_case_const(name, b"te") => H3_BIT_TE,
        4 if eq_ignore_ascii_case_const(name, b"host") => H3_BIT_HOST,
        6 if eq_ignore_ascii_case_const(name, b"accept") => H3_BIT_ACCEPT,
        7 if eq_ignore_ascii_case_const(name, b"upgrade") => H3_BIT_UPGRADE,
        10 => {
            if eq_ignore_ascii_case_const(name, b"connection") {
                H3_BIT_CONNECTION
            } else if eq_ignore_ascii_case_const(name, b"keep-alive") {
                H3_BIT_KEEP_ALIVE
            } else if eq_ignore_ascii_case_const(name, b"user-agent") {
                H3_BIT_USER_AGENT
            } else {
                0
            }
        }
        12 => {
            if eq_ignore_ascii_case_const(name, b"content-type") {
                H3_BIT_CONTENT_TYPE
            } else if eq_ignore_ascii_case_const(name, b"x-request-id") {
                H3_BIT_X_REQUEST_ID
            } else {
                0
            }
        }
        14 if eq_ignore_ascii_case_const(name, b"content-length") => H3_BIT_CONTENT_LENGTH,
        16 if eq_ignore_ascii_case_const(name, b"proxy-connection") => H3_BIT_PROXY_CONNECTION,
        17 if eq_ignore_ascii_case_const(name, b"transfer-encoding") => H3_BIT_TRANSFER_ENCODING,
        _ => 0,
    }
}

/// Sanitizes downstream or upstream headers in-place by removing prohibited
/// connection-specific header fields according to RFC 9114 Section 4.2.
#[inline]
pub fn sanitize_headers(headers: &mut HeaderWorkspace) {
    if headers.is_empty() {
        return;
    }
    let mask = headers.proto_mask();
    if h3_is_indexed(mask) && (mask & H3_DISALLOWED_MASK) == 0 {
        return;
    }
    headers.retain(|name, val| !is_prohibited_header(name, val));
    headers.clear_proto_mask_bits(H3_DISALLOWED_MASK);
}

/// Returns true if a header field is prohibited in HTTP/3 according to RFC 9114 Section 4.2.
#[inline]
pub fn is_prohibited_header(name: &HeaderName, val: &http::HeaderValue) -> bool {
    if *name == http::header::CONNECTION
        || *name == http::header::TRANSFER_ENCODING
        || *name == http::header::UPGRADE
        || name.as_str().eq_ignore_ascii_case("keep-alive")
        || name.as_str().eq_ignore_ascii_case("proxy-connection")
    {
        return true;
    }
    if *name == http::header::TE {
        let is_trailers = val
            .to_str()
            .is_ok_and(|s| s.trim().eq_ignore_ascii_case("trailers"));
        return !is_trailers;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn test_removes_prohibited_h3_headers() {
        let mut headers = HeaderWorkspace::empty(8);
        headers.insert(
            http::header::CONNECTION,
            HeaderValue::from_static("keep-alive"),
        );
        headers.insert(
            HeaderName::from_static("keep-alive"),
            HeaderValue::from_static("timeout=5"),
        );
        headers.insert(
            HeaderName::from_static("proxy-connection"),
            HeaderValue::from_static("close"),
        );
        headers.insert(
            http::header::TRANSFER_ENCODING,
            HeaderValue::from_static("chunked"),
        );
        headers.insert(http::header::UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );

        sanitize_headers(&mut headers);

        assert!(headers.get(http::header::CONNECTION).is_none());
        assert!(headers.get("keep-alive").is_none());
        assert!(headers.get("proxy-connection").is_none());
        assert!(headers.get(http::header::TRANSFER_ENCODING).is_none());
        assert!(headers.get(http::header::UPGRADE).is_none());
        assert_eq!(
            headers.get(http::header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
    }

    #[test]
    fn test_te_trailers_preserved() {
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(http::header::TE, HeaderValue::from_static("trailers"));
        sanitize_headers(&mut headers);
        assert_eq!(headers.get(http::header::TE).unwrap(), "trailers");

        let mut invalid_headers = HeaderWorkspace::empty(4);
        invalid_headers.insert(http::header::TE, HeaderValue::from_static("gzip"));
        sanitize_headers(&mut invalid_headers);
        assert!(invalid_headers.get(http::header::TE).is_none());
    }
}
