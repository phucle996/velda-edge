use std::borrow::Cow;

use bytes::{BufMut, Bytes, BytesMut};
use http::header::{HeaderName, HeaderValue};
use http::{StatusCode, Uri};
use velda_core::memory::header::{
    DEFAULT_HEADER_CAPACITY, HeaderWorkspace, MAX_WIRE_HEADERS, X_REQUEST_ID, header_key,
};

use crate::outcome::Http3Outcome;
use crate::proto::huffman::decode_huffman_bytes;

#[rustfmt::skip]
pub static STATIC_TABLE: [(&str, &str); 99] = [
    (":authority", ""),
    (":path", "/"),
    ("age", "0"),
    ("content-disposition", ""),
    ("content-length", "0"),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("referer", ""),
    ("set-cookie", ""),
    (":method", "CONNECT"),
    (":method", "DELETE"),
    (":method", "GET"),
    (":method", "HEAD"),
    (":method", "OPTIONS"),
    (":method", "POST"),
    (":method", "PUT"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "103"),
    (":status", "200"),
    (":status", "304"),
    (":status", "404"),
    (":status", "503"),
    ("accept", "*/*"),
    ("accept", "application/dns-message"),
    ("accept-encoding", "gzip, deflate, br"),
    ("accept-ranges", "bytes"),
    ("access-control-allow-headers", "cache-control, content-type"),
    ("access-control-allow-headers", "content-type"),
    ("access-control-allow-origin", "*"),
    ("cache-control", "max-age=0"),
    ("cache-control", "max-age=2592000"),
    ("cache-control", "max-age=604800"),
    ("cache-control", "no-cache"),
    ("cache-control", "no-store"),
    ("cache-control", "public, max-age=31536000"),
    ("content-encoding", "br"),
    ("content-encoding", "gzip"),
    ("content-type", "application/dns-message"),
    ("content-type", "application/javascript"),
    ("content-type", "application/json"),
    ("content-type", "application/x-www-form-urlencoded"),
    ("content-type", "image/gif"),
    ("content-type", "image/jpeg"),
    ("content-type", "image/png"),
    ("content-type", "text/css"),
    ("content-type", "text/html; charset=utf-8"),
    ("content-type", "text/plain"),
    ("content-type", "text/plain;charset=utf-8"),
    ("range", "bytes=0-"),
    ("strict-transport-security", "max-age=31536000"),
    ("strict-transport-security", "max-age=31536000; includesubdomains; preload"),
    ("strict-transport-security", "max-age=31536000; includesubdomains"),
    ("vary", "accept-encoding"),
    ("vary", "origin"),
    ("x-content-type-options", "nosniff"),
    ("x-xss-protection", "1; mode=block"),
    (":status", "100"),
    (":status", "204"),
    (":status", "206"),
    (":status", "302"),
    (":status", "400"),
    (":status", "403"),
    (":status", "421"),
    (":status", "425"),
    (":status", "500"),
    ("accept-language", ""),
    ("access-control-allow-credentials", "FALSE"),
    ("access-control-allow-credentials", "TRUE"),
    ("access-control-allow-headers", "*"),
    ("access-control-allow-methods", "get"),
    ("access-control-allow-methods", "get, post, options"),
    ("access-control-allow-methods", "options"),
    ("access-control-expose-headers", "content-length"),
    ("access-control-request-headers", "content-type"),
    ("access-control-request-method", "get"),
    ("access-control-request-method", "post"),
    ("alt-svc", "clear"),
    ("authorization", ""),
    ("content-security-policy", "script-src 'none'; object-src 'none'; base-uri 'none'"),
    ("early-data", "1"),
    ("expect-ct", ""),
    ("forwarded", ""),
    ("server", ""),
    ("origin", ""),
    ("timing-allow-origin", "*"),
    ("x-forwarded-for", ""),
    ("x-frame-options", "deny"),
    ("x-frame-options", "sameorigin"),
    ("content-type", "text/plain;charset=utf-8"),
    ("content-type", "text/plain"),
    ("content-length", ""),
    ("te", "trailers"),
];

const STATIC_TABLE_KEYS: [u64; 99] = {
    let mut keys = [0u64; 99];
    let mut i = 0;
    while i < 99 {
        keys[i] = header_key(STATIC_TABLE[i].0.as_bytes());
        i += 1;
    }
    keys
};

const STATIC_TABLE_BITS: [u32; 99] = {
    let mut bits = [0u32; 99];
    let mut i = 0;
    while i < 99 {
        bits[i] = crate::headers::h3_bit_for_name_bytes(STATIC_TABLE[i].0.as_bytes());
        i += 1;
    }
    bits
};

static STATIC_HEADER_NAMES: [Option<HeaderName>; 99] = {
    use std::mem::MaybeUninit;
    let mut arr: [MaybeUninit<Option<HeaderName>>; 99] = [const { MaybeUninit::uninit() }; 99];
    let mut i = 0;
    while i < 99 {
        let name = STATIC_TABLE[i].0;
        let val = if name.as_bytes()[0] == b':' {
            None
        } else {
            Some(HeaderName::from_static(name))
        };
        arr[i].write(val);
        i += 1;
    }
    // SAFETY: All 99 elements in [0..99] are initialized above prior to transmuting.
    unsafe {
        std::mem::transmute::<[MaybeUninit<Option<HeaderName>>; 99], [Option<HeaderName>; 99]>(arr)
    }
};

static STATIC_HEADER_VALUES: [HeaderValue; 99] = {
    use std::mem::MaybeUninit;
    let mut arr: [MaybeUninit<HeaderValue>; 99] = [const { MaybeUninit::uninit() }; 99];
    let mut i = 0;
    while i < 99 {
        arr[i].write(HeaderValue::from_static(STATIC_TABLE[i].1));
        i += 1;
    }
    // SAFETY: All 99 elements in [0..99] are initialized above prior to transmuting.
    unsafe { std::mem::transmute::<[MaybeUninit<HeaderValue>; 99], [HeaderValue; 99]>(arr) }
};

const KEY_X_REQUEST_ID: u64 = header_key(b"x-request-id");
const KEY_HOST: u64 = header_key(b"host");
const KEY_X_REAL_IP: u64 = header_key(b"x-real-ip");
const KEY_X_FORWARDED_FOR: u64 = header_key(b"x-forwarded-for");
const KEY_X_FORWARDED_PROTO: u64 = header_key(b"x-forwarded-proto");
const KEY_X_FORWARDED_PORT: u64 = header_key(b"x-forwarded-port");
const KEY_X_FORWARDED_HOST: u64 = header_key(b"x-forwarded-host");
const KEY_FORWARDED: u64 = header_key(b"forwarded");
const KEY_CONNECTION: u64 = header_key(b"connection");
const KEY_KEEP_ALIVE: u64 = header_key(b"keep-alive");
const KEY_PROXY_CONNECTION: u64 = header_key(b"proxy-connection");
const KEY_TRANSFER_ENCODING: u64 = header_key(b"transfer-encoding");
const KEY_UPGRADE: u64 = header_key(b"upgrade");
const KEY_TE: u64 = header_key(b"te");

const X_REAL_IP: HeaderName = HeaderName::from_static("x-real-ip");
const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
const X_FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
const X_FORWARDED_PORT: HeaderName = HeaderName::from_static("x-forwarded-port");
const X_FORWARDED_HOST: HeaderName = HeaderName::from_static("x-forwarded-host");
const FORWARDED: HeaderName = HeaderName::from_static("forwarded");

#[derive(Debug, Clone, Copy)]
pub struct H3ForwardingAddrs {
    pub peer_ip: u128,
    pub local_ip: u128,
    pub local_port_be: u16,
}

#[derive(Debug, Clone)]
pub struct H3IngressEnrich {
    pub request_id: HeaderValue,
    pub forwarding: Option<H3ForwardingAddrs>,
}

#[inline]
fn static_header_name(idx: usize) -> Option<HeaderName> {
    STATIC_HEADER_NAMES.get(idx)?.clone()
}

#[derive(Debug, Clone)]
pub struct DecodedHeaders {
    pub method: Option<velda_core::HttpMethod>,
    pub uri: Option<Uri>,
    pub status: Option<StatusCode>,
    pub headers: HeaderWorkspace,
    pub declared_content_length: Option<u64>,
    pub has_scheme: bool,
    pub pseudo_order: u8,
}

impl Default for DecodedHeaders {
    #[inline]
    fn default() -> Self {
        Self {
            method: None,
            uri: None,
            status: None,
            headers: HeaderWorkspace::empty(DEFAULT_HEADER_CAPACITY),
            declared_content_length: None,
            has_scheme: false,
            pseudo_order: 0,
        }
    }
}

fn decode_prefixed_int(slice: &[u8], prefix_bits: u8) -> Option<(u64, usize)> {
    if slice.is_empty() || !(1..=8).contains(&prefix_bits) {
        return None;
    }
    let max_prefix = if prefix_bits == 8 {
        u8::MAX as u64
    } else {
        (1u64 << prefix_bits) - 1
    };
    let mask = max_prefix as u8;
    let first = (slice[0] & mask) as u64;
    if first < max_prefix {
        return Some((first, 1));
    }
    let mut val = first;
    let mut m: u32 = 0;
    let mut consumed = 1;
    for &b in &slice[1..] {
        consumed += 1;
        let added = ((b & 0x7f) as u64).checked_shl(m)?;
        val = val.checked_add(added)?;
        m += 7;
        if (b & 0x80) == 0 {
            return Some((val, consumed));
        }
        if m >= 63 {
            return None;
        }
    }
    None
}

pub fn encode_prefixed_int(val: u64, prefix_bits: u8, first_byte_prefix: u8, dst: &mut BytesMut) {
    let max_prefix = (1u64 << prefix_bits) - 1;
    if val < max_prefix {
        dst.put_u8(first_byte_prefix | (val as u8));
    } else {
        dst.put_u8(first_byte_prefix | (max_prefix as u8));
        let mut rem = val - max_prefix;
        while rem >= 128 {
            dst.put_u8(((rem & 0x7f) as u8) | 0x80);
            rem >>= 7;
        }
        dst.put_u8(rem as u8);
    }
}

#[inline]
fn decode_string_literal_bytes(slice: &[u8], prefix_bits: u8) -> Option<(Cow<'_, [u8]>, usize)> {
    if slice.is_empty() || prefix_bits >= 8 {
        return None;
    }
    let h_bit_mask = 1u8 << prefix_bits;
    let is_huffman = (slice[0] & h_bit_mask) != 0;
    let (len, consumed) = decode_prefixed_int(slice, prefix_bits)?;
    let len_usize = usize::try_from(len).ok()?;
    let start = consumed;
    let end = start.checked_add(len_usize)?;
    let data = slice.get(start..end)?;
    if is_huffman {
        decode_huffman_bytes(data).map(|v| (Cow::Owned(v), end))
    } else {
        Some((Cow::Borrowed(data), end))
    }
}

pub fn encode_string_literal(bytes: &[u8], dst: &mut BytesMut) {
    encode_prefixed_int(bytes.len() as u64, 7, 0x00, dst);
    dst.put_slice(bytes);
}

pub fn encode_literal_name_and_value(name: &[u8], val: &[u8], dst: &mut BytesMut) {
    encode_prefixed_int(name.len() as u64, 3, 0x20, dst);
    dst.put_slice(name);
    encode_string_literal(val, dst);
}

fn find_static_name(name: &str) -> Option<u64> {
    match name {
        ":authority" => Some(0),
        ":path" => Some(1),
        "age" => Some(2),
        "content-disposition" => Some(3),
        "content-length" => Some(4),
        "cookie" => Some(5),
        "date" => Some(6),
        "etag" => Some(7),
        "if-modified-since" => Some(8),
        "if-none-match" => Some(9),
        "last-modified" => Some(10),
        "link" => Some(11),
        "location" => Some(12),
        "referer" => Some(13),
        "set-cookie" => Some(14),
        ":method" => Some(15),
        ":scheme" => Some(22),
        ":status" => Some(24),
        "accept" => Some(29),
        "accept-encoding" => Some(31),
        "accept-ranges" => Some(32),
        "access-control-allow-headers" => Some(33),
        "access-control-allow-origin" => Some(35),
        "cache-control" => Some(36),
        "content-encoding" => Some(42),
        "content-type" => Some(44),
        "range" => Some(55),
        "strict-transport-security" => Some(56),
        "vary" => Some(59),
        "x-content-type-options" => Some(61),
        "x-xss-protection" => Some(62),
        "accept-language" => Some(72),
        "access-control-allow-credentials" => Some(73),
        "access-control-allow-methods" => Some(76),
        "access-control-expose-headers" => Some(79),
        "access-control-request-headers" => Some(80),
        "access-control-request-method" => Some(81),
        "alt-svc" => Some(83),
        "authorization" => Some(84),
        "content-security-policy" => Some(85),
        "early-data" => Some(86),
        "expect-ct" => Some(87),
        "forwarded" => Some(88),
        "server" => Some(89),
        "origin" => Some(90),
        "timing-allow-origin" => Some(91),
        "x-forwarded-for" => Some(92),
        "x-frame-options" => Some(93),
        "te" => Some(98),
        _ => {
            for (idx, &(sname, _)) in STATIC_TABLE.iter().enumerate() {
                if sname.eq_ignore_ascii_case(name) {
                    return Some(idx as u64);
                }
            }
            None
        }
    }
}

pub fn decode_qpack(slice: &[u8]) -> Result<DecodedHeaders, Http3Outcome> {
    decode_qpack_internal(slice, None, 64 * 1024)
}

pub fn decode_qpack_ingress(
    slice: &[u8],
    enrich: H3IngressEnrich,
) -> Result<DecodedHeaders, Http3Outcome> {
    decode_qpack_internal(slice, Some(enrich), 64 * 1024)
}

pub fn decode_qpack_ingress_with_limit(
    slice: &[u8],
    enrich: H3IngressEnrich,
    max_header_size: usize,
) -> Result<DecodedHeaders, Http3Outcome> {
    decode_qpack_internal(slice, Some(enrich), max_header_size)
}

#[inline]
fn bytes_to_header_value(raw: Cow<'_, [u8]>) -> Option<HeaderValue> {
    match raw {
        Cow::Borrowed(b) => HeaderValue::from_bytes(b).ok(),
        Cow::Owned(v) => HeaderValue::from_maybe_shared(Bytes::from(v)).ok(),
    }
}

struct QpackDecodeState {
    is_ingress: bool,
    has_forwarding: bool,
    max_header_size: usize,
    decoded_bytes: usize,
    saw_regular_header: bool,
    pseudo_mask: u8,
    pseudo_seq: [u8; 4],
    pseudo_seq_len: usize,
    h3_mask: u32,
    rem_slots: usize,
    decoded: DecodedHeaders,
    raw_path: Option<String>,
    raw_authority: Option<String>,
    raw_scheme: Option<String>,
}

fn decode_qpack_internal(
    mut slice: &[u8],
    enrich: Option<H3IngressEnrich>,
    max_header_size: usize,
) -> Result<DecodedHeaders, Http3Outcome> {
    if slice.len() < 2 {
        return Err(Http3Outcome::H3("QPACK block too short for prefix".into()));
    }

    let (req_insert_count, ric_consumed) = decode_prefixed_int(slice, 8)
        .ok_or_else(|| Http3Outcome::H3("Invalid Required Insert Count".into()))?;
    if req_insert_count != 0 {
        return Err(Http3Outcome::H3(
            "Dynamic QPACK Required Insert Count must be 0".into(),
        ));
    }
    slice = &slice[ric_consumed..];

    if slice.is_empty() {
        return Err(Http3Outcome::H3("QPACK block missing Delta Base".into()));
    }
    let (_delta_base, db_consumed) = decode_prefixed_int(slice, 7)
        .ok_or_else(|| Http3Outcome::H3("Invalid Delta Base".into()))?;
    slice = &slice[db_consumed..];

    let is_ingress = enrich.is_some();
    let forwarding = enrich.as_ref().and_then(|e| e.forwarding);
    let has_forwarding = forwarding.is_some();

    let mut st = QpackDecodeState {
        is_ingress,
        has_forwarding,
        max_header_size,
        decoded_bytes: 0,
        saw_regular_header: false,
        pseudo_mask: 0,
        pseudo_seq: [0u8; 4],
        pseudo_seq_len: 0,
        h3_mask: crate::headers::H3_BIT_INDEXED,
        rem_slots: MAX_WIRE_HEADERS,
        decoded: DecodedHeaders::default(),
        raw_path: None,
        raw_authority: None,
        raw_scheme: None,
    };

    let mut peer_ip_buf = [0u8; 48];
    let mut peer_ip_len = 0usize;

    if let Some(meta) = enrich {
        st.h3_mask |= crate::headers::H3_BIT_X_REQUEST_ID;
        st.decoded
            .headers
            .push_prehashed_bypass(KEY_X_REQUEST_ID, X_REQUEST_ID, meta.request_id);
        if let Some(fwd) = meta.forwarding {
            let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(fwd.peer_ip);
            let len = ip_len.min(peer_ip_buf.len());
            peer_ip_buf[..len].copy_from_slice(&ip_buf[..len]);
            peer_ip_len = len;

            if let Ok(ip_val) = HeaderValue::from_bytes(&peer_ip_buf[..len]) {
                st.decoded
                    .headers
                    .push_prehashed(KEY_X_REAL_IP, X_REAL_IP, ip_val.clone());
                st.decoded
                    .headers
                    .push_prehashed(KEY_X_FORWARDED_FOR, X_FORWARDED_FOR, ip_val);
            }
            st.decoded.headers.push_prehashed(
                KEY_X_FORWARDED_PROTO,
                X_FORWARDED_PROTO,
                HeaderValue::from_static("https"),
            );
            st.decoded.headers.push_prehashed(
                KEY_X_FORWARDED_PORT,
                X_FORWARDED_PORT,
                HeaderValue::from(u16::from_be(fwd.local_port_be)),
            );
            st.rem_slots -= 7;
        } else {
            st.rem_slots -= 1;
        }
    }

    while !slice.is_empty() {
        let first = slice[0];

        if (first & 0xc0) == 0xc0 {
            let (idx, consumed) = decode_prefixed_int(slice, 6)
                .ok_or_else(|| Http3Outcome::H3("Invalid Indexed Field Line".into()))?;
            slice = &slice[consumed..];

            let idx_usize = usize::try_from(idx).map_err(|_| {
                Http3Outcome::H3(format!("Static table index out of bounds: {idx}"))
            })?;
            let (name, val) = STATIC_TABLE.get(idx_usize).ok_or_else(|| {
                Http3Outcome::H3(format!("Static table index out of bounds: {idx}"))
            })?;

            apply_header_bytes(
                &mut st,
                name.as_bytes(),
                Cow::Borrowed(val.as_bytes()),
                Some(idx_usize),
                true,
            )?;
        } else if (first & 0xc0) == 0x40 {
            let is_static = (first & 0x10) != 0;
            let (idx, consumed) = decode_prefixed_int(slice, 4)
                .ok_or_else(|| Http3Outcome::H3("Invalid Literal with Name Reference".into()))?;
            slice = &slice[consumed..];

            if !is_static {
                return Err(Http3Outcome::H3(
                    "Dynamic table references not enabled (table capacity is 0)".into(),
                ));
            }

            let idx_usize = usize::try_from(idx).map_err(|_| {
                Http3Outcome::H3(format!("Static table index out of bounds: {idx}"))
            })?;
            let name = STATIC_TABLE
                .get(idx_usize)
                .ok_or_else(|| {
                    Http3Outcome::H3(format!("Static table index out of bounds: {idx}"))
                })?
                .0;

            let (val, consumed_val) = decode_string_literal_bytes(slice, 7)
                .ok_or_else(|| Http3Outcome::H3("Invalid string literal value".into()))?;
            slice = &slice[consumed_val..];

            apply_header_bytes(&mut st, name.as_bytes(), val, Some(idx_usize), false)?;
        } else if (first & 0xe0) == 0x20 {
            let (name, consumed_name) = decode_string_literal_bytes(slice, 3)
                .ok_or_else(|| Http3Outcome::H3("Invalid literal field name".into()))?;
            slice = &slice[consumed_name..];

            let (val, consumed_val) = decode_string_literal_bytes(slice, 7)
                .ok_or_else(|| Http3Outcome::H3("Invalid literal field value".into()))?;
            slice = &slice[consumed_val..];

            apply_header_bytes(&mut st, &name, val, None, false)?;
        } else {
            return Err(Http3Outcome::H3(format!(
                "Unsupported QPACK field representation: {first:#x}"
            )));
        }
    }

    let mut decoded = st.decoded;
    let h3_mask = st.h3_mask;
    decoded.pseudo_order = velda_core::bitfield::encode_pseudo_order(
        &st.pseudo_seq[..st.pseudo_seq_len.min(st.pseudo_seq.len())],
    );
    decoded.has_scheme = st.raw_scheme.is_some();

    if let Some(path) = st.raw_path {
        let uri_str = if let (Some(scheme), Some(auth)) = (st.raw_scheme, st.raw_authority) {
            Cow::Owned(format!("{scheme}://{auth}{path}"))
        } else {
            Cow::Borrowed(path.as_str())
        };
        let u = uri_str
            .parse::<Uri>()
            .map_err(|_| Http3Outcome::H3("Invalid :path or authority URI".into()))?;
        decoded.uri = Some(u);
    } else if let Some(auth) = st.raw_authority {
        let u = auth
            .parse::<Uri>()
            .map_err(|_| Http3Outcome::H3("Invalid :authority URI".into()))?;
        decoded.uri = Some(u);
    }

    if let Some(fwd) = forwarding {
        let host_hdr = if (h3_mask & crate::headers::H3_BIT_HOST) != 0 {
            decoded
                .headers
                .get_prehashed(&crate::headers::H3_KEY_HOST)
                .cloned()
        } else {
            None
        };
        let host_str = host_hdr.as_ref().and_then(|v| v.to_str().ok()).or_else(|| {
            decoded
                .uri
                .as_ref()
                .and_then(|u| u.authority().map(|a| a.as_str()).or_else(|| u.host()))
        });

        if let Some(h) = host_str
            && let Ok(hv) = HeaderValue::from_str(h)
        {
            decoded
                .headers
                .push_prehashed(KEY_X_FORWARDED_HOST, X_FORWARDED_HOST, hv);
        }

        let mut fwd_buf = [0u8; 256];
        let mut rem = &mut fwd_buf[..];
        let push = |dst: &mut &mut [u8], src: &[u8]| {
            if let Some((slot, rest)) = std::mem::take(dst).split_at_mut_checked(src.len()) {
                slot.copy_from_slice(src);
                *dst = rest;
            }
        };

        let peer_bytes = &peer_ip_buf[..peer_ip_len];
        push(&mut rem, b"for=");
        if velda_core::lut::ip::is_v4_u128(fwd.peer_ip) {
            push(&mut rem, peer_bytes);
        } else {
            push(&mut rem, b"\"[");
            push(&mut rem, peer_bytes);
            push(&mut rem, b"]\"");
        }

        push(&mut rem, b";proto=https;by=");
        let (local_buf, local_len) = velda_core::lut::ip::format_ip_bytes(fwd.local_ip);
        if let Some(local_bytes) = local_buf.get(..local_len) {
            if velda_core::lut::ip::is_v4_u128(fwd.local_ip) {
                push(&mut rem, local_bytes);
            } else {
                push(&mut rem, b"\"[");
                push(&mut rem, local_bytes);
                push(&mut rem, b"]\"");
            }
        }

        if let Some(h) = host_str {
            let h_bytes = h.as_bytes();
            if !h_bytes.iter().any(|&b| b == b'"' || b == b'\\') && rem.len() >= 8 + h_bytes.len() {
                push(&mut rem, b";host=\"");
                push(&mut rem, h_bytes);
                push(&mut rem, b"\"");
            }
        }

        let written = 256 - rem.len();
        if let Some(fwd_bytes) = fwd_buf.get(..written)
            && let Ok(val) = HeaderValue::from_bytes(fwd_bytes)
        {
            decoded
                .headers
                .push_prehashed(KEY_FORWARDED, FORWARDED, val);
        }
    }

    decoded.headers.set_proto_mask(h3_mask);
    Ok(decoded)
}

#[inline]
fn apply_header_bytes(
    st: &mut QpackDecodeState,
    name: &[u8],
    val: Cow<'_, [u8]>,
    static_idx: Option<usize>,
    is_static_val: bool,
) -> Result<(), Http3Outcome> {
    st.decoded_bytes = st
        .decoded_bytes
        .saturating_add(name.len())
        .saturating_add(val.len())
        .saturating_add(32);
    if st.decoded_bytes > st.max_header_size {
        return Err(Http3Outcome::H3(
            "Header field section exceeds MAX_FIELD_SECTION_SIZE".into(),
        ));
    }

    if name.starts_with(b":") {
        if st.saw_regular_header {
            return Err(Http3Outcome::H3(
                "Pseudo-header received after regular header".into(),
            ));
        }
        match name {
            b":method" => {
                if (st.pseudo_mask & 0x01) != 0 {
                    return Err(Http3Outcome::H3("Duplicate :method pseudo-header".into()));
                }
                st.pseudo_mask |= 0x01;
                if st.pseudo_seq_len < 4 {
                    st.pseudo_seq[st.pseudo_seq_len] = velda_core::bitfield::PSEUDO_METHOD;
                    st.pseudo_seq_len += 1;
                }
                if let Some(m) = velda_core::HttpMethod::from_bytes_strict(&val) {
                    st.decoded.method = Some(m);
                } else {
                    return Err(Http3Outcome::H3(
                        "Invalid or unsupported :method pseudo-header".into(),
                    ));
                }
            }
            b":path" => {
                if (st.pseudo_mask & 0x02) != 0 {
                    return Err(Http3Outcome::H3("Duplicate :path pseudo-header".into()));
                }
                st.pseudo_mask |= 0x02;
                if st.pseudo_seq_len < 4 {
                    st.pseudo_seq[st.pseudo_seq_len] = velda_core::bitfield::PSEUDO_PATH;
                    st.pseudo_seq_len += 1;
                }
                let s = std::str::from_utf8(&val)
                    .map_err(|_| Http3Outcome::H3("Non-UTF8 :path pseudo-header".into()))?;
                if s.is_empty() {
                    return Err(Http3Outcome::H3("Empty :path pseudo-header".into()));
                }
                st.raw_path = Some(s.to_owned());
            }
            b":scheme" => {
                if (st.pseudo_mask & 0x04) != 0 {
                    return Err(Http3Outcome::H3("Duplicate :scheme pseudo-header".into()));
                }
                st.pseudo_mask |= 0x04;
                if st.pseudo_seq_len < 4 {
                    st.pseudo_seq[st.pseudo_seq_len] = velda_core::bitfield::PSEUDO_SCHEME;
                    st.pseudo_seq_len += 1;
                }
                let s = std::str::from_utf8(&val)
                    .map_err(|_| Http3Outcome::H3("Non-UTF8 :scheme pseudo-header".into()))?;
                if s.is_empty() {
                    return Err(Http3Outcome::H3("Empty :scheme pseudo-header".into()));
                }
                st.raw_scheme = Some(s.to_owned());
            }
            b":authority" => {
                if (st.pseudo_mask & 0x08) != 0 {
                    return Err(Http3Outcome::H3(
                        "Duplicate :authority pseudo-header".into(),
                    ));
                }
                st.pseudo_mask |= 0x08;
                if st.pseudo_seq_len < 4 {
                    st.pseudo_seq[st.pseudo_seq_len] = velda_core::bitfield::PSEUDO_AUTHORITY;
                    st.pseudo_seq_len += 1;
                }
                let s = std::str::from_utf8(&val)
                    .map_err(|_| Http3Outcome::H3("Non-UTF8 :authority pseudo-header".into()))?;
                st.raw_authority = Some(s.to_owned());
                let hval = bytes_to_header_value(val)
                    .ok_or_else(|| Http3Outcome::H3("Invalid :authority bytes".into()))?;
                if (st.h3_mask & crate::headers::H3_BIT_HOST) == 0 {
                    let Some(next) = st.rem_slots.checked_sub(1) else {
                        return Err(Http3Outcome::H3(
                            "Header count exceeds MAX_WIRE_HEADERS".into(),
                        ));
                    };
                    st.rem_slots = next;
                    st.h3_mask |= crate::headers::H3_BIT_HOST;
                    st.decoded
                        .headers
                        .push_prehashed(KEY_HOST, http::header::HOST, hval);
                }
            }
            b":status" => {
                if (st.pseudo_mask & 0x10) != 0 {
                    return Err(Http3Outcome::H3("Duplicate :status pseudo-header".into()));
                }
                st.pseudo_mask |= 0x10;
                let s = std::str::from_utf8(&val)
                    .map_err(|_| Http3Outcome::H3("Non-UTF8 :status pseudo-header".into()))?;
                let sc = s
                    .parse::<u16>()
                    .ok()
                    .and_then(|c| StatusCode::from_u16(c).ok())
                    .ok_or_else(|| Http3Outcome::H3("Invalid :status code".into()))?;
                st.decoded.status = Some(sc);
            }
            _ => {
                return Err(Http3Outcome::H3("Unknown HTTP/3 pseudo-header".into()));
            }
        }
        return Ok(());
    }

    st.saw_regular_header = true;
    if name.is_empty() || name.iter().any(|b| b.is_ascii_uppercase()) {
        return Err(Http3Outcome::H3(
            "Invalid or uppercase HTTP/3 header name".into(),
        ));
    }

    let (key_hash, h3_bit, hname) = if let Some(idx) = static_idx
        && let Some(static_name) = static_header_name(idx)
    {
        (STATIC_TABLE_KEYS[idx], STATIC_TABLE_BITS[idx], static_name)
    } else if let Ok(parsed_name) = HeaderName::from_bytes(name) {
        let name_bytes = parsed_name.as_str().as_bytes();
        (
            header_key(name_bytes),
            crate::headers::h3_bit_for_name_bytes(name_bytes),
            parsed_name,
        )
    } else {
        return Err(Http3Outcome::H3("Invalid HTTP/3 header field name".into()));
    };

    if (key_hash == KEY_CONNECTION && hname == http::header::CONNECTION)
        || (key_hash == KEY_KEEP_ALIVE && hname.as_str() == "keep-alive")
        || (key_hash == KEY_PROXY_CONNECTION && hname.as_str() == "proxy-connection")
        || (key_hash == KEY_TRANSFER_ENCODING && hname == http::header::TRANSFER_ENCODING)
        || (key_hash == KEY_UPGRADE && hname == http::header::UPGRADE)
    {
        return Err(Http3Outcome::H3(
            "Forbidden connection-specific header in HTTP/3".into(),
        ));
    }

    if st.is_ingress {
        if key_hash == KEY_X_REQUEST_ID && hname == X_REQUEST_ID {
            return Ok(());
        }
        if st.has_forwarding
            && ((key_hash == KEY_X_FORWARDED_FOR && hname == X_FORWARDED_FOR)
                || (key_hash == KEY_X_REAL_IP && hname == X_REAL_IP)
                || (key_hash == KEY_X_FORWARDED_PROTO && hname == X_FORWARDED_PROTO)
                || (key_hash == KEY_X_FORWARDED_PORT && hname == X_FORWARDED_PORT)
                || (key_hash == KEY_X_FORWARDED_HOST && hname == X_FORWARDED_HOST)
                || (key_hash == KEY_FORWARDED && hname == FORWARDED))
        {
            return Ok(());
        }
    }

    let hval = if is_static_val
        && let Some(idx) = static_idx
        && let Some(static_val) = STATIC_HEADER_VALUES.get(idx)
    {
        static_val.clone()
    } else if let Some(parsed_val) = bytes_to_header_value(val) {
        parsed_val
    } else {
        return Err(Http3Outcome::H3("Invalid HTTP/3 header value bytes".into()));
    };

    if key_hash == KEY_TE
        && hname == http::header::TE
        && !hval
            .to_str()
            .is_ok_and(|s| s.eq_ignore_ascii_case("trailers"))
    {
        return Err(Http3Outcome::H3(
            "Invalid TE header in HTTP/3 (only 'trailers' permitted)".into(),
        ));
    }

    if key_hash == KEY_HOST && hname == http::header::HOST {
        let host_str = hval
            .to_str()
            .map_err(|_| Http3Outcome::H3("Non-ASCII Host header in HTTP/3".into()))?;
        if let Some(auth) = st.raw_authority.as_deref() {
            if !host_str.eq_ignore_ascii_case(auth) {
                return Err(Http3Outcome::H3(
                    "HTTP/3 Host header mismatches :authority".into(),
                ));
            }
            return Ok(());
        }
        if (st.h3_mask & crate::headers::H3_BIT_HOST) != 0 {
            return Err(Http3Outcome::H3("Duplicate Host header in HTTP/3".into()));
        }
    }

    if hname == http::header::CONTENT_LENGTH {
        let cl_bytes = hval.as_bytes();
        if cl_bytes.is_empty() || !cl_bytes.iter().all(|b| b.is_ascii_digit()) {
            return Err(Http3Outcome::H3(
                "Invalid Content-Length header in HTTP/3".into(),
            ));
        }
        let parsed = std::str::from_utf8(cl_bytes)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| Http3Outcome::H3("Content-Length overflow in HTTP/3".into()))?;
        if let Some(prev) = st.decoded.declared_content_length {
            if prev != parsed {
                return Err(Http3Outcome::H3(
                    "Conflicting Content-Length headers in HTTP/3".into(),
                ));
            }
            return Ok(());
        }
        st.decoded.declared_content_length = Some(parsed);
    }

    let Some(next) = st.rem_slots.checked_sub(1) else {
        return Err(Http3Outcome::H3(
            "Header count exceeds MAX_WIRE_HEADERS".into(),
        ));
    };
    st.rem_slots = next;
    st.h3_mask |= h3_bit;
    st.decoded.headers.push_prehashed(key_hash, hname, hval);
    Ok(())
}

pub fn encode_qpack_response(status: StatusCode, headers: &HeaderWorkspace, dst: &mut BytesMut) {
    dst.put_u8(0x00);
    dst.put_u8(0x00);

    let status_code = status.as_u16();
    let static_idx = match status_code {
        100 => Some(63),
        103 => Some(24),
        200 => Some(25),
        204 => Some(64),
        206 => Some(65),
        302 => Some(66),
        304 => Some(26),
        400 => Some(67),
        403 => Some(68),
        404 => Some(27),
        421 => Some(69),
        425 => Some(70),
        500 => Some(71),
        503 => Some(28),
        _ => None,
    };

    if let Some(idx) = static_idx {
        encode_prefixed_int(idx, 6, 0xc0, dst);
    } else {
        encode_prefixed_int(24, 4, 0x50, dst);
        let s = status.as_str();
        encode_string_literal(s.as_bytes(), dst);
    }

    for (name, val) in headers.iter() {
        let name_str = name.as_str();
        let val_bytes = val.as_bytes();

        if let Some(name_idx) = find_static_name(name_str) {
            encode_prefixed_int(name_idx, 4, 0x50, dst);
            encode_string_literal(val_bytes, dst);
        } else {
            encode_literal_name_and_value(name_str.as_bytes(), val_bytes, dst);
        }
    }
}

pub fn encode_qpack_request(
    method: &velda_core::HttpMethod,
    uri: &Uri,
    headers: &HeaderWorkspace,
    dst: &mut BytesMut,
) {
    dst.put_u8(0x00);
    dst.put_u8(0x00);

    let method_idx = match *method {
        velda_core::HttpMethod::Get => Some(17),
        velda_core::HttpMethod::Post => Some(20),
        velda_core::HttpMethod::Put => Some(21),
        velda_core::HttpMethod::Delete => Some(16),
        velda_core::HttpMethod::Head => Some(18),
        velda_core::HttpMethod::Options => Some(19),
        velda_core::HttpMethod::Connect => Some(15),
        _ => None,
    };
    if let Some(idx) = method_idx {
        encode_prefixed_int(idx, 6, 0xc0, dst);
    } else {
        encode_prefixed_int(17, 4, 0x50, dst);
        encode_string_literal(method.as_str().as_bytes(), dst);
    }

    let scheme = uri.scheme_str().unwrap_or("https");
    if scheme == "https" {
        encode_prefixed_int(23, 6, 0xc0, dst);
    } else if scheme == "http" {
        encode_prefixed_int(22, 6, 0xc0, dst);
    } else {
        encode_prefixed_int(23, 4, 0x50, dst);
        encode_string_literal(scheme.as_bytes(), dst);
    }

    let path = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
    if path == "/" {
        encode_prefixed_int(1, 6, 0xc0, dst);
    } else {
        encode_prefixed_int(1, 4, 0x50, dst);
        encode_string_literal(path.as_bytes(), dst);
    }

    let mask = headers.proto_mask();
    let indexed = crate::headers::h3_is_indexed(mask);
    if let Some(auth) = uri.authority() {
        encode_prefixed_int(0, 4, 0x50, dst);
        encode_string_literal(auth.as_str().as_bytes(), dst);
    } else if (!indexed || (mask & crate::headers::H3_BIT_HOST) != 0)
        && let Some(host) = headers
            .get_prehashed(&crate::headers::H3_KEY_HOST)
            .and_then(|h| h.to_str().ok())
    {
        encode_prefixed_int(0, 4, 0x50, dst);
        encode_string_literal(host.as_bytes(), dst);
    }

    let check_host = !indexed || (mask & crate::headers::H3_BIT_HOST) != 0;
    let fast_clean = indexed && (mask & crate::headers::H3_DISALLOWED_MASK) == 0;
    for (name, val) in headers.iter() {
        if check_host && name == http::header::HOST {
            continue;
        }
        if !fast_clean && crate::headers::is_prohibited_header(name, val) {
            continue;
        }
        let name_str = name.as_str();
        let val_bytes = val.as_bytes();
        if let Some(name_idx) = find_static_name(name_str) {
            encode_prefixed_int(name_idx, 4, 0x50, dst);
            encode_string_literal(val_bytes, dst);
        } else {
            encode_literal_name_and_value(name_str.as_bytes(), val_bytes, dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_int_and_static_table() {
        for prefix in [3, 4, 6, 7, 8] {
            for val in [0, 15, 63, 127, 500, 10000] {
                let mut buf = BytesMut::new();
                encode_prefixed_int(val, prefix, 0, &mut buf);
                assert_eq!(decode_prefixed_int(&buf, prefix), Some((val, buf.len())));
            }
        }
        assert_eq!(decode_prefixed_int(&[0x00], 0), None);
        assert_eq!(decode_prefixed_int(&[0x00], 9), None);
        assert_eq!(
            decode_prefixed_int(
                &[
                    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
                ],
                8
            ),
            None
        );

        for (idx, &(name, val)) in STATIC_TABLE.iter().enumerate() {
            if name.starts_with(':') {
                assert!(static_header_name(idx).is_none());
            } else {
                assert_eq!(static_header_name(idx).unwrap().as_str(), name);
            }
            assert_eq!(STATIC_HEADER_VALUES[idx].to_str().unwrap(), val);
        }
    }

    #[test]
    fn response_roundtrip() {
        let mut buf = BytesMut::new();
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            http::header::SERVER,
            HeaderValue::from_static("Velda-Edge-H3"),
        );

        encode_qpack_response(StatusCode::OK, &headers, &mut buf);

        let decoded = decode_qpack(&buf).unwrap();
        assert_eq!(decoded.status, Some(StatusCode::OK));
        assert_eq!(
            decoded.headers.get("content-type").unwrap(),
            "application/json"
        );
        assert_eq!(decoded.headers.get("server").unwrap(), "Velda-Edge-H3");
    }

    #[test]
    fn request_roundtrip() {
        let mut buf = BytesMut::new();
        let mut headers = HeaderWorkspace::empty(8);
        headers.insert(
            http::header::USER_AGENT,
            HeaderValue::from_static("curl/8.5.0"),
        );
        headers.insert(
            http::header::TRANSFER_ENCODING,
            HeaderValue::from_static("chunked"),
        );
        headers.insert(
            http::header::CONNECTION,
            HeaderValue::from_static("keep-alive"),
        );
        headers.insert(http::header::TE, HeaderValue::from_static("gzip"));

        let uri: Uri = "https://example.com/api/v1/status".parse().unwrap();
        encode_qpack_request(&velda_core::HttpMethod::Post, &uri, &headers, &mut buf);

        let decoded = decode_qpack(&buf).unwrap();
        assert_eq!(decoded.method, Some(velda_core::HttpMethod::Post));
        assert_eq!(decoded.uri.unwrap().path(), "/api/v1/status");
        assert_eq!(decoded.headers.get("user-agent").unwrap(), "curl/8.5.0");
        assert!(
            decoded
                .headers
                .get(http::header::TRANSFER_ENCODING)
                .is_none()
        );
        assert!(decoded.headers.get(http::header::CONNECTION).is_none());
        assert!(decoded.headers.get(http::header::TE).is_none());
    }

    #[test]
    fn decode_ingress() {
        let mut buf = BytesMut::new();
        buf.put_u8(0x00);
        buf.put_u8(0x00);
        encode_prefixed_int(17, 6, 0xc0, &mut buf);
        encode_prefixed_int(23, 6, 0xc0, &mut buf);
        encode_prefixed_int(0, 4, 0x50, &mut buf);
        encode_string_literal(b"quic.example.com", &mut buf);
        encode_prefixed_int(1, 4, 0x50, &mut buf);
        encode_string_literal(b"/test", &mut buf);
        encode_literal_name_and_value(b"x-request-id", b"spoofed-id", &mut buf);
        encode_literal_name_and_value(b"x-forwarded-for", b"203.0.113.195", &mut buf);
        encode_literal_name_and_value(b"x-custom", b"ok", &mut buf);

        let enrich = H3IngressEnrich {
            request_id: HeaderValue::from_static("auth-req-id"),
            forwarding: Some(H3ForwardingAddrs {
                peer_ip: velda_core::lut::ip::v4_to_u128(0xC000_021E),
                local_ip: velda_core::lut::ip::v4_to_u128(0x0A00_0001),
                local_port_be: 443u16.to_be(),
            }),
        };
        let dec = decode_qpack_ingress(&buf, enrich.clone()).unwrap();

        assert_eq!(dec.headers.get("x-request-id").unwrap(), "auth-req-id");
        assert!(
            dec.headers
                .bypass_headers()
                .any(|(n, v)| n == X_REQUEST_ID && v == "auth-req-id")
        );
        assert_eq!(dec.headers.get("x-forwarded-for").unwrap(), "192.0.2.30");
        assert_eq!(dec.headers.get("x-real-ip").unwrap(), "192.0.2.30");
        assert_eq!(dec.headers.get("x-forwarded-proto").unwrap(), "https");
        assert_eq!(dec.headers.get("x-forwarded-port").unwrap(), "443");
        assert_eq!(
            dec.headers.get("x-forwarded-host").unwrap(),
            "quic.example.com"
        );
        assert_eq!(
            dec.headers.get("forwarded").unwrap(),
            "for=192.0.2.30;proto=https;by=10.0.0.1;host=\"quic.example.com\""
        );
        assert_eq!(dec.headers.get("x-custom").unwrap(), "ok");

        encode_literal_name_and_value(b"connection", b"close", &mut buf);
        assert!(decode_qpack_ingress(&buf, enrich).is_err());
    }
}
