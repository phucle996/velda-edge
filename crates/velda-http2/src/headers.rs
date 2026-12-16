use http::header::{HeaderName, HeaderValue};
use velda_core::HeaderKey;
use velda_core::memory::header::{HeaderWorkspace, PROTO_MASK_INDEXED};

const H2_PROTO_TAG_MASK: u32 = 0xE000_0000;
pub(crate) const H2_BIT_INDEXED: u32 = PROTO_MASK_INDEXED | (1 << 29);
pub const H2_BIT_HOST: u32 = 1 << 0;
const H2_BIT_CONNECTION: u32 = 1 << 1;
const H2_BIT_KEEP_ALIVE: u32 = 1 << 2;
const H2_BIT_PROXY_CONNECTION: u32 = 1 << 3;
pub const H2_BIT_TRANSFER_ENCODING: u32 = 1 << 4;
const H2_BIT_UPGRADE: u32 = 1 << 5;
const H2_BIT_TE: u32 = 1 << 6;
pub const H2_BIT_CONTENT_LENGTH: u32 = 1 << 7;
pub const H2_BIT_CONTENT_TYPE: u32 = 1 << 8;
pub const H2_BIT_USER_AGENT: u32 = 1 << 9;
pub const H2_BIT_ACCEPT: u32 = 1 << 10;
pub const H2_BIT_X_REQUEST_ID: u32 = 1 << 11;
pub(crate) const H2_BIT_ALT_SVC: u32 = 1 << 12;

pub const H2_DISALLOWED_MASK: u32 = H2_BIT_CONNECTION
    | H2_BIT_KEEP_ALIVE
    | H2_BIT_PROXY_CONNECTION
    | H2_BIT_TRANSFER_ENCODING
    | H2_BIT_UPGRADE
    | H2_BIT_TE;

pub const H2_KEY_HOST: HeaderKey = HeaderKey::from_static("host");
pub const H2_KEY_CONTENT_LENGTH: HeaderKey = HeaderKey::from_static("content-length");
pub const H2_KEY_TRANSFER_ENCODING: HeaderKey = HeaderKey::from_static("transfer-encoding");
pub const H2_KEY_CONTENT_TYPE: HeaderKey = HeaderKey::from_static("content-type");
pub const H2_KEY_USER_AGENT: HeaderKey = HeaderKey::from_static("user-agent");
pub const H2_KEY_ACCEPT: HeaderKey = HeaderKey::from_static("accept");
pub const H2_KEY_X_REQUEST_ID: HeaderKey = HeaderKey::from_static("x-request-id");

#[inline(always)]
pub const fn h2_is_indexed(mask: u32) -> bool {
    (mask & H2_PROTO_TAG_MASK) == H2_BIT_INDEXED
}

#[inline(always)]
pub const fn h2_has_bit(mask: u32, bit: u32) -> bool {
    !h2_is_indexed(mask) || (mask & bit) != 0
}

#[inline(always)]
const fn eq_ignore_ascii_case_const(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        let ca = a[i].to_ascii_lowercase();
        if ca != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline(always)]
pub(crate) const fn h2_bit_for_name_bytes(name: &[u8]) -> u32 {
    match name.len() {
        2 if eq_ignore_ascii_case_const(name, b"te") => H2_BIT_TE,
        4 if eq_ignore_ascii_case_const(name, b"host") => H2_BIT_HOST,
        6 if eq_ignore_ascii_case_const(name, b"accept") => H2_BIT_ACCEPT,
        7 => {
            if eq_ignore_ascii_case_const(name, b"upgrade") {
                H2_BIT_UPGRADE
            } else if eq_ignore_ascii_case_const(name, b"alt-svc") {
                H2_BIT_ALT_SVC
            } else {
                0
            }
        }
        10 => {
            if eq_ignore_ascii_case_const(name, b"connection") {
                H2_BIT_CONNECTION
            } else if eq_ignore_ascii_case_const(name, b"keep-alive") {
                H2_BIT_KEEP_ALIVE
            } else if eq_ignore_ascii_case_const(name, b"user-agent") {
                H2_BIT_USER_AGENT
            } else {
                0
            }
        }
        12 => {
            if eq_ignore_ascii_case_const(name, b"content-type") {
                H2_BIT_CONTENT_TYPE
            } else if eq_ignore_ascii_case_const(name, b"x-request-id") {
                H2_BIT_X_REQUEST_ID
            } else {
                0
            }
        }
        14 if eq_ignore_ascii_case_const(name, b"content-length") => H2_BIT_CONTENT_LENGTH,
        16 if eq_ignore_ascii_case_const(name, b"proxy-connection") => H2_BIT_PROXY_CONNECTION,
        17 if eq_ignore_ascii_case_const(name, b"transfer-encoding") => H2_BIT_TRANSFER_ENCODING,
        _ => 0,
    }
}

#[inline]
pub(crate) fn is_disallowed_h2_header(name: &HeaderName, value: &HeaderValue) -> bool {
    let s = name.as_str();
    if s.starts_with(':') {
        return true;
    }
    match s.len() {
        2 if name == http::header::TE => !value
            .to_str()
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("trailers")),
        7 => name == http::header::UPGRADE,
        10 => name == http::header::CONNECTION || s == "keep-alive",
        16 => s == "proxy-connection",
        17 => name == http::header::TRANSFER_ENCODING,
        _ => false,
    }
}

#[inline]
pub fn sanitize_workspace_headers(headers: &HeaderWorkspace) -> HeaderWorkspace {
    let mask = headers.proto_mask();
    if h2_is_indexed(mask) && (mask & H2_DISALLOWED_MASK) == 0 {
        return headers.clone();
    }
    let mut out = HeaderWorkspace::empty(headers.len().max(1));
    let mut out_mask = H2_BIT_INDEXED;
    for (name, val) in headers.iter() {
        if !is_disallowed_h2_header(name, val) {
            out_mask |= h2_bit_for_name_bytes(name.as_str().as_bytes());
            out.append(name.clone(), val.clone());
        }
    }
    out.set_proto_mask(out_mask);
    out
}

#[inline]
pub fn sanitize_workspace_headers_owned(headers: HeaderWorkspace) -> HeaderWorkspace {
    let mask = headers.proto_mask();
    if h2_is_indexed(mask) && (mask & H2_DISALLOWED_MASK) == 0 {
        return headers;
    }
    sanitize_workspace_headers(&headers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header::{CONNECTION, CONTENT_TYPE, TE, TRANSFER_ENCODING, UPGRADE};

    #[test]
    fn sanitize_headers() {
        let mut ws = HeaderWorkspace::empty(8);
        ws.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        ws.insert(CONNECTION, HeaderValue::from_static("keep-alive"));
        ws.insert(
            HeaderName::from_static("keep-alive"),
            HeaderValue::from_static("timeout=5"),
        );
        ws.insert(
            HeaderName::from_static("proxy-connection"),
            HeaderValue::from_static("keep-alive"),
        );
        ws.insert(TRANSFER_ENCODING, HeaderValue::from_static("chunked"));
        ws.insert(UPGRADE, HeaderValue::from_static("websocket"));
        ws.insert(TE, HeaderValue::from_static("trailers"));

        let clean = sanitize_workspace_headers(&ws);
        assert_eq!(clean.get(CONTENT_TYPE).unwrap(), "application/json");
        assert_eq!(clean.get(TE).unwrap(), "trailers");
        assert!(clean.get(CONNECTION).is_none());
        assert!(clean.get("keep-alive").is_none());
        assert!(clean.get("proxy-connection").is_none());
        assert!(clean.get(TRANSFER_ENCODING).is_none());
        assert!(clean.get(UPGRADE).is_none());

        let mut bad_te = HeaderWorkspace::empty(2);
        bad_te.insert(TE, HeaderValue::from_static("gzip, deflate"));
        assert!(sanitize_workspace_headers(&bad_te).get(TE).is_none());

        let mut multi = HeaderWorkspace::empty(4);
        multi.append(
            http::header::SET_COOKIE,
            HeaderValue::from_static("a=1; Path=/"),
        );
        multi.append(
            http::header::SET_COOKIE,
            HeaderValue::from_static("b=2; Path=/"),
        );
        let sanitized_multi = sanitize_workspace_headers(&multi);
        let cookies: Vec<_> = sanitized_multi.get_all(http::header::SET_COOKIE).collect();
        assert_eq!(cookies.len(), 2);
    }
}
