use std::borrow::Cow;

use bytes::{Buf, BufMut, Bytes, BytesMut};
use http::header::{HeaderName, HeaderValue};
use http::{StatusCode, Uri};
use velda_core::HttpMethod;
use velda_core::memory::header::{
    DEFAULT_HEADER_CAPACITY, HeaderWorkspace, MAX_WIRE_HEADERS, X_REQUEST_ID, header_key,
};

use crate::outcome::GrpcOutcome;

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

#[inline]
pub fn encode_varint(val: u64, dst: &mut BytesMut) {
    if val < 64 {
        dst.put_u8(val as u8);
    } else if val < 16384 {
        dst.put_u16((val as u16) | 0x4000);
    } else if val < 1073741824 {
        dst.put_u32((val as u32) | 0x8000_0000);
    } else {
        dst.put_u64(val | 0xc000_0000_0000_0000);
    }
}

#[inline]
fn decode_varint_slice(slice: &[u8]) -> Option<(u64, usize)> {
    let &first = slice.first()?;
    let prefix = first >> 6;
    let len = 1usize << prefix;
    if slice.len() < len {
        return None;
    }
    let mut val = (first & 0x3f) as u64;
    for &b in &slice[1..len] {
        val = (val << 8) | (b as u64);
    }
    Some((val, len))
}

#[inline]
pub fn decode_varint(buf: &mut BytesMut) -> Option<u64> {
    let (val, len) = decode_varint_slice(buf)?;
    buf.advance(len);
    Some(val)
}

#[inline]
pub fn encode_prefixed_int(val: u64, prefix_bits: u8, prefix_mask: u8, dst: &mut BytesMut) {
    let max_prefix = (1u64 << prefix_bits) - 1;
    if val < max_prefix {
        dst.put_u8(prefix_mask | (val as u8));
    } else {
        dst.put_u8(prefix_mask | (max_prefix as u8));
        let mut rem = val - max_prefix;
        while rem >= 128 {
            dst.put_u8(((rem & 0x7f) as u8) | 0x80);
            rem >>= 7;
        }
        dst.put_u8(rem as u8);
    }
}

#[inline]
pub fn decode_prefixed_int(slice: &[u8], prefix_bits: u8) -> Option<(u64, usize)> {
    if slice.is_empty() || !(1..=8).contains(&prefix_bits) {
        return None;
    }
    let max_prefix = if prefix_bits == 8 {
        u8::MAX as u64
    } else {
        (1u64 << prefix_bits) - 1
    };
    let first = (slice[0] as u64) & max_prefix;
    if first < max_prefix {
        return Some((first, 1));
    }
    let mut val = first;
    let mut shift: u32 = 0;
    let mut consumed = 1;
    while consumed < slice.len() {
        let b = slice[consumed];
        consumed += 1;
        let added = ((b & 0x7f) as u64).checked_shl(shift)?;
        val = val.checked_add(added)?;
        shift += 7;
        if (b & 0x80) == 0 {
            return Some((val, consumed));
        }
        if shift >= 63 {
            return None;
        }
    }
    None
}

#[inline]
pub fn encode_string_literal(bytes: &[u8], dst: &mut BytesMut) {
    encode_prefixed_int(bytes.len() as u64, 7, 0x00, dst);
    dst.put_slice(bytes);
}

#[inline]
fn decode_string_literal_bytes(slice: &[u8], prefix_bits: u8) -> Option<(Cow<'_, [u8]>, usize)> {
    if slice.is_empty() || prefix_bits >= 8 {
        return None;
    }
    let is_huffman = (slice[0] & (1u8 << prefix_bits)) != 0;
    let (len, consumed) = decode_prefixed_int(slice, prefix_bits)?;
    let len_usize = usize::try_from(len).ok()?;
    let start = consumed;
    let end = start.checked_add(len_usize)?;
    let data = slice.get(start..end)?;
    if is_huffman {
        velda_http2::proto::huffman::decode_huffman_bytes(data).map(|v| (Cow::Owned(v), end))
    } else {
        Some((Cow::Borrowed(data), end))
    }
}

#[derive(Debug, Clone)]
pub enum UdpFrame {
    Data(Bytes),
    Headers(Bytes),
    Settings(Vec<(u64, u64)>),
    Other(u64, Bytes),
}

pub fn decode_udp_frame(buf: &mut BytesMut) -> Result<Option<UdpFrame>, GrpcOutcome> {
    let Some((frame_type, type_len)) = decode_varint_slice(buf) else {
        return Ok(None);
    };
    let Some((length, len_len)) = decode_varint_slice(&buf[type_len..]) else {
        return Ok(None);
    };
    let header_len = type_len + len_len;
    let Ok(payload_len) = usize::try_from(length) else {
        return Err(GrpcOutcome::Protocol(
            "HTTP/3 gRPC frame payload length exceeds address space".into(),
        ));
    };
    let Some(total_len) = header_len.checked_add(payload_len) else {
        return Err(GrpcOutcome::Protocol(
            "HTTP/3 gRPC frame total length overflows address space".into(),
        ));
    };
    if buf.len() < total_len {
        return Ok(None);
    }
    buf.advance(header_len);
    let payload = buf.split_to(payload_len).freeze();

    let frame = match frame_type {
        0x00 => UdpFrame::Data(payload),
        0x01 => UdpFrame::Headers(payload),
        0x04 => {
            let mut rem = &payload[..];
            let mut settings = Vec::new();
            while let Some((id, id_len)) = decode_varint_slice(rem) {
                rem = &rem[id_len..];
                let Some((val, val_len)) = decode_varint_slice(rem) else {
                    break;
                };
                rem = &rem[val_len..];
                settings.push((id, val));
            }
            UdpFrame::Settings(settings)
        }
        t => UdpFrame::Other(t, payload),
    };
    Ok(Some(frame))
}

pub fn encode_udp_frame(frame: &UdpFrame, dst: &mut BytesMut) {
    match frame {
        UdpFrame::Data(payload) => {
            encode_varint(0x00, dst);
            encode_varint(payload.len() as u64, dst);
            dst.put_slice(payload);
        }
        UdpFrame::Headers(payload) => {
            encode_varint(0x01, dst);
            encode_varint(payload.len() as u64, dst);
            dst.put_slice(payload);
        }
        UdpFrame::Settings(settings) => {
            let mut payload = BytesMut::new();
            for (id, val) in settings {
                encode_varint(*id, &mut payload);
                encode_varint(*val, &mut payload);
            }
            encode_varint(0x04, dst);
            encode_varint(payload.len() as u64, dst);
            dst.extend_from_slice(&payload);
        }
        UdpFrame::Other(t, payload) => {
            encode_varint(*t, dst);
            encode_varint(payload.len() as u64, dst);
            dst.put_slice(payload);
        }
    }
}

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
        bits[i] = crate::wire::grpc_bit_for_name_bytes(STATIC_TABLE[i].0.as_bytes());
        i += 1;
    }
    bits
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
const PROTO_HTTPS_VAL: HeaderValue = HeaderValue::from_static("https");

#[derive(Debug, Clone, Copy)]
pub struct GrpcUdpForwardingAddrs {
    pub peer_ip: u128,
    pub local_ip: u128,
    pub local_port_be: u16,
}

#[derive(Debug, Clone)]
pub struct GrpcUdpIngressEnrich {
    pub request_id: HeaderValue,
    pub forwarding: Option<GrpcUdpForwardingAddrs>,
}

#[derive(Debug)]
pub struct DecodedHeaders {
    pub method: Option<HttpMethod>,
    pub uri: Option<Uri>,
    pub status: Option<StatusCode>,
    pub headers: HeaderWorkspace,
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
            pseudo_order: 0,
        }
    }
}

pub fn decode_qpack(slice: &[u8]) -> Result<DecodedHeaders, GrpcOutcome> {
    decode_qpack_internal(slice, None)
}

pub fn decode_qpack_ingress(
    slice: &[u8],
    enrich: GrpcUdpIngressEnrich,
) -> Result<DecodedHeaders, GrpcOutcome> {
    decode_qpack_internal(slice, Some(enrich))
}

fn decode_qpack_internal(
    mut slice: &[u8],
    enrich: Option<GrpcUdpIngressEnrich>,
) -> Result<DecodedHeaders, GrpcOutcome> {
    if slice.len() < 2 {
        return Err(GrpcOutcome::Internal(
            "QPACK field section too short for prefix".into(),
        ));
    }
    let (_ric, ric_consumed) = decode_prefixed_int(slice, 8)
        .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK RIC".into()))?;
    slice = &slice[ric_consumed..];

    let (_base, base_consumed) = decode_prefixed_int(slice, 7)
        .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK Base".into()))?;
    slice = &slice[base_consumed..];

    let mut decoded = DecodedHeaders::default();
    let is_ingress = enrich.is_some();
    let forwarding = enrich.as_ref().and_then(|e| e.forwarding);
    let has_forwarding = forwarding.is_some();
    let mut rem_slots = MAX_WIRE_HEADERS;

    let mut peer_ip_buf = [0u8; 48];
    let mut peer_ip_len = 0usize;
    let mut grpc_mask: u32 = crate::wire::GRPC_BIT_INDEXED;

    if let Some(meta) = enrich {
        grpc_mask |= crate::wire::GRPC_BIT_X_REQUEST_ID;
        decoded
            .headers
            .push_prehashed_bypass(KEY_X_REQUEST_ID, X_REQUEST_ID, meta.request_id);
        if let Some(fwd) = meta.forwarding {
            let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(fwd.peer_ip);
            let len = ip_len.min(peer_ip_buf.len());
            peer_ip_buf[..len].copy_from_slice(&ip_buf[..len]);
            peer_ip_len = len;

            if let Ok(ip_val) = HeaderValue::from_bytes(&peer_ip_buf[..len]) {
                decoded
                    .headers
                    .push_prehashed(KEY_X_REAL_IP, X_REAL_IP, ip_val.clone());
                decoded
                    .headers
                    .push_prehashed(KEY_X_FORWARDED_FOR, X_FORWARDED_FOR, ip_val);
            }
            decoded.headers.push_prehashed(
                KEY_X_FORWARDED_PROTO,
                X_FORWARDED_PROTO,
                PROTO_HTTPS_VAL,
            );
            decoded.headers.push_prehashed(
                KEY_X_FORWARDED_PORT,
                X_FORWARDED_PORT,
                velda_core::memory::header::resolve_u64_header_value(
                    u16::from_be(fwd.local_port_be) as u64,
                ),
            );
            rem_slots -= 7;
        } else {
            rem_slots -= 1;
        }
    }
    let mut raw_path: Option<String> = None;
    let mut raw_authority: Option<String> = None;
    let mut raw_scheme: Option<String> = None;
    let mut pseudo_seq = [0u8; 4];
    let mut pseudo_seq_len = 0usize;

    while !slice.is_empty() {
        let first = slice[0];
        if (first & 0x80) != 0 {
            let is_static = (first & 0x40) != 0;
            let (idx, consumed) = decode_prefixed_int(slice, 6)
                .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK index".into()))?;
            slice = &slice[consumed..];

            if is_static
                && let Ok(idx_usize) = usize::try_from(idx)
                && let Some(&(name, val)) = STATIC_TABLE.get(idx_usize)
            {
                apply_header_pair_bytes(
                    name.as_bytes(),
                    val.as_bytes(),
                    Some(idx_usize),
                    true,
                    is_ingress,
                    has_forwarding,
                    &mut pseudo_seq,
                    &mut pseudo_seq_len,
                    &mut grpc_mask,
                    &mut rem_slots,
                    &mut decoded,
                    &mut raw_path,
                    &mut raw_authority,
                    &mut raw_scheme,
                )?;
            }
        } else if (first & 0x40) != 0 {
            let is_static = (first & 0x10) != 0;
            let (name_idx, consumed) = decode_prefixed_int(slice, 4)
                .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK name index".into()))?;
            slice = &slice[consumed..];

            let (val, val_consumed) = decode_string_literal_bytes(slice, 7)
                .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK value string".into()))?;
            slice = &slice[val_consumed..];

            if is_static
                && let Ok(idx_usize) = usize::try_from(name_idx)
                && let Some(&(name, _)) = STATIC_TABLE.get(idx_usize)
            {
                apply_header_pair_bytes(
                    name.as_bytes(),
                    &val,
                    Some(idx_usize),
                    false,
                    is_ingress,
                    has_forwarding,
                    &mut pseudo_seq,
                    &mut pseudo_seq_len,
                    &mut grpc_mask,
                    &mut rem_slots,
                    &mut decoded,
                    &mut raw_path,
                    &mut raw_authority,
                    &mut raw_scheme,
                )?;
            }
        } else if (first & 0x20) != 0 {
            let (name, name_consumed) = decode_string_literal_bytes(slice, 3)
                .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK literal name".into()))?;
            slice = &slice[name_consumed..];

            let (val, val_consumed) = decode_string_literal_bytes(slice, 7)
                .ok_or_else(|| GrpcOutcome::Internal("malformed QPACK literal value".into()))?;
            slice = &slice[val_consumed..];

            apply_header_pair_bytes(
                &name,
                &val,
                None,
                false,
                is_ingress,
                has_forwarding,
                &mut pseudo_seq,
                &mut pseudo_seq_len,
                &mut grpc_mask,
                &mut rem_slots,
                &mut decoded,
                &mut raw_path,
                &mut raw_authority,
                &mut raw_scheme,
            )?;
        } else {
            break;
        }
    }

    decoded.pseudo_order = velda_core::bitfield::encode_pseudo_order(
        &pseudo_seq[..pseudo_seq_len.min(pseudo_seq.len())],
    );

    if let Some(path) = raw_path {
        let uri_str = if let (Some(scheme), Some(auth)) = (raw_scheme, raw_authority) {
            std::borrow::Cow::Owned(format!("{scheme}://{auth}{path}"))
        } else {
            std::borrow::Cow::Borrowed(path.as_str())
        };
        if let Ok(u) = uri_str.parse::<Uri>() {
            decoded.uri = Some(u);
        }
    } else if let Some(auth) = raw_authority
        && let Ok(u) = auth.parse::<Uri>()
    {
        decoded.uri = Some(u);
    }
    if decoded.method.is_none() {
        decoded.method = Some(HttpMethod::Post);
    }

    if let Some(fwd) = forwarding {
        let auth_hdr = if (grpc_mask & crate::wire::GRPC_BIT_HOST) != 0 {
            decoded
                .headers
                .get_prehashed(&crate::wire::GRPC_KEY_HOST)
                .cloned()
        } else {
            None
        };
        let auth_str = auth_hdr.as_ref().and_then(|v| v.to_str().ok()).or_else(|| {
            decoded
                .uri
                .as_ref()
                .and_then(|u| u.authority().map(|a| a.as_str()).or_else(|| u.host()))
        });

        if let Some(auth) = auth_str
            && let Ok(val) = HeaderValue::from_str(auth)
        {
            decoded
                .headers
                .push_prehashed(KEY_X_FORWARDED_HOST, X_FORWARDED_HOST, val);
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

        if let Some(auth) = auth_str {
            let auth_bytes = auth.as_bytes();
            if !auth_bytes.iter().any(|&b| b == b'"' || b == b'\\')
                && rem.len() >= 8 + auth_bytes.len()
            {
                push(&mut rem, b";host=\"");
                push(&mut rem, auth_bytes);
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

    decoded.headers.set_proto_mask(grpc_mask);
    Ok(decoded)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn apply_header_pair_bytes(
    name: &[u8],
    val: &[u8],
    static_idx: Option<usize>,
    is_static_val: bool,
    is_ingress: bool,
    has_forwarding: bool,
    pseudo_seq: &mut [u8; 4],
    pseudo_seq_len: &mut usize,
    grpc_mask: &mut u32,
    rem_slots: &mut usize,
    decoded: &mut DecodedHeaders,
    raw_path: &mut Option<String>,
    raw_authority: &mut Option<String>,
    raw_scheme: &mut Option<String>,
) -> Result<(), GrpcOutcome> {
    if name.starts_with(b":") {
        match name {
            b":method" => {
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_METHOD;
                    *pseudo_seq_len += 1;
                }
                let Some(m) = HttpMethod::from_bytes_strict(val) else {
                    return Err(GrpcOutcome::Protocol("unsupported HTTP method".into()));
                };
                decoded.method = Some(m);
            }
            b":path" => {
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_PATH;
                    *pseudo_seq_len += 1;
                }
                if let Ok(s) = std::str::from_utf8(val) {
                    *raw_path = Some(s.to_owned());
                }
            }
            b":authority" => {
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_AUTHORITY;
                    *pseudo_seq_len += 1;
                }
                if let Ok(s) = std::str::from_utf8(val) {
                    *raw_authority = Some(s.to_owned());
                }
                if let Ok(v) = HeaderValue::from_bytes(val)
                    && (*grpc_mask & crate::wire::GRPC_BIT_HOST) == 0
                {
                    let Some(next) = rem_slots.checked_sub(1) else {
                        return Err(GrpcOutcome::Protocol("header count exceeds limit".into()));
                    };
                    *rem_slots = next;
                    *grpc_mask |= crate::wire::GRPC_BIT_HOST;
                    decoded
                        .headers
                        .push_prehashed(KEY_HOST, http::header::HOST, v);
                }
            }
            b":scheme" => {
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_SCHEME;
                    *pseudo_seq_len += 1;
                }
                if let Ok(s) = std::str::from_utf8(val) {
                    *raw_scheme = Some(s.to_owned());
                }
            }
            b":status" => {
                if let Ok(s) = std::str::from_utf8(val)
                    && let Ok(code) = s.parse::<u16>()
                    && let Ok(sc) = StatusCode::from_u16(code)
                {
                    decoded.status = Some(sc);
                }
            }
            _ => {}
        }
        return Ok(());
    }

    if name.is_empty() || name.iter().any(|b| b.is_ascii_uppercase()) {
        return Err(GrpcOutcome::Protocol(
            "invalid or uppercase header name in gRPC UDP".into(),
        ));
    }

    let Some(next) = rem_slots.checked_sub(1) else {
        return Err(GrpcOutcome::Protocol("header count exceeds limit".into()));
    };
    *rem_slots = next;

    let (key_hash, grpc_bit, hname) = if let Some(idx) = static_idx
        && let Some(Some(static_hname)) = STATIC_HEADER_NAMES.get(idx)
    {
        (
            STATIC_TABLE_KEYS[idx],
            STATIC_TABLE_BITS[idx],
            static_hname.clone(),
        )
    } else if let Ok(parsed) = HeaderName::from_bytes(name) {
        let name_bytes = parsed.as_str().as_bytes();
        (
            header_key(name_bytes),
            crate::wire::grpc_bit_for_name_bytes(name_bytes),
            parsed,
        )
    } else {
        return Err(GrpcOutcome::Protocol("invalid header name bytes".into()));
    };

    if (key_hash == KEY_CONNECTION && hname == http::header::CONNECTION)
        || (key_hash == KEY_KEEP_ALIVE && hname.as_str() == "keep-alive")
        || (key_hash == KEY_PROXY_CONNECTION && hname.as_str() == "proxy-connection")
        || (key_hash == KEY_TRANSFER_ENCODING && hname == http::header::TRANSFER_ENCODING)
        || (key_hash == KEY_UPGRADE && hname == http::header::UPGRADE)
    {
        return Err(GrpcOutcome::Protocol(
            "forbidden connection-specific header in gRPC UDP".into(),
        ));
    }

    if is_ingress {
        if key_hash == KEY_X_REQUEST_ID && hname == X_REQUEST_ID {
            return Ok(());
        }
        if has_forwarding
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
    } else if let Ok(v) = HeaderValue::from_bytes(val) {
        v
    } else {
        return Err(GrpcOutcome::Protocol("invalid header value bytes".into()));
    };

    if is_ingress
        && has_forwarding
        && key_hash == KEY_TE
        && hname == http::header::TE
        && !hval
            .to_str()
            .is_ok_and(|s| s.trim().eq_ignore_ascii_case("trailers"))
    {
        return Ok(());
    }

    *grpc_mask |= grpc_bit;
    decoded.headers.push_prehashed(key_hash, hname, hval);
    Ok(())
}

pub fn encode_qpack_response(status: StatusCode, headers: &HeaderWorkspace, dst: &mut BytesMut) {
    dst.put_u8(0x00);
    dst.put_u8(0x00);

    if status == StatusCode::OK {
        dst.put_u8(0xc0 | 25);
    } else {
        encode_prefixed_int(24, 4, 0x50, dst);
        let s_str = status.as_str();
        encode_string_literal(s_str.as_bytes(), dst);
    }

    for (name, val) in headers.iter() {
        let name_str = name.as_str();
        encode_prefixed_int(name_str.len() as u64, 3, 0x20, dst);
        dst.put_slice(name_str.as_bytes());
        encode_string_literal(val.as_bytes(), dst);
    }
}

pub fn encode_qpack_request(
    method: &HttpMethod,
    uri: &Uri,
    headers: &HeaderWorkspace,
    dst: &mut BytesMut,
) {
    dst.put_u8(0x00);
    dst.put_u8(0x00);

    let method_idx = match *method {
        HttpMethod::Post => Some(20),
        HttpMethod::Get => Some(17),
        HttpMethod::Put => Some(21),
        HttpMethod::Delete => Some(16),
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
    let check_host = crate::wire::grpc_has_bit(mask, crate::wire::GRPC_BIT_HOST);
    if let Some(auth) = uri.authority() {
        encode_prefixed_int(0, 4, 0x50, dst);
        encode_string_literal(auth.as_str().as_bytes(), dst);
    } else if check_host
        && let Some(host) = headers
            .get_prehashed(&crate::wire::GRPC_KEY_HOST)
            .and_then(|h| h.to_str().ok())
    {
        encode_prefixed_int(0, 4, 0x50, dst);
        encode_string_literal(host.as_bytes(), dst);
    }

    for (name, val) in headers.iter() {
        if check_host && name == http::header::HOST {
            continue;
        }
        let name_str = name.as_str();
        encode_prefixed_int(name_str.len() as u64, 3, 0x20, dst);
        dst.put_slice(name_str.as_bytes());
        encode_string_literal(val.as_bytes(), dst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_ingress() {
        let mut buf = BytesMut::new();
        buf.put_u8(0x00);
        buf.put_u8(0x00);
        encode_prefixed_int(20, 6, 0xc0, &mut buf);
        encode_prefixed_int(23, 6, 0xc0, &mut buf);
        encode_prefixed_int(0, 4, 0x50, &mut buf);
        encode_string_literal(b"udp-grpc.internal", &mut buf);
        encode_prefixed_int(1, 4, 0x50, &mut buf);
        encode_string_literal(b"/pkg.Svc/Call", &mut buf);

        let push_lit = |dst: &mut BytesMut, k: &[u8], v: &[u8]| {
            encode_prefixed_int(k.len() as u64, 3, 0x20, dst);
            dst.put_slice(k);
            encode_string_literal(v, dst);
        };
        push_lit(&mut buf, b"x-request-id", b"spoofed-id");
        push_lit(&mut buf, b"x-forwarded-for", b"10.0.0.99");
        push_lit(&mut buf, b"te", b"trailers");
        push_lit(&mut buf, b"content-type", b"application/grpc");

        let enrich = GrpcUdpIngressEnrich {
            request_id: HeaderValue::from_static("auth-grpc-id"),
            forwarding: Some(GrpcUdpForwardingAddrs {
                peer_ip: velda_core::lut::ip::v4_to_u128(0xC0A8_0101),
                local_ip: velda_core::lut::ip::v4_to_u128(0x0A00_0001),
                local_port_be: 443u16.to_be(),
            }),
        };
        let dec = decode_qpack_ingress(&buf, enrich.clone()).unwrap();

        assert_eq!(dec.headers.get("x-request-id").unwrap(), "auth-grpc-id");
        assert!(
            dec.headers
                .bypass_headers()
                .any(|(n, v)| n == X_REQUEST_ID && v == "auth-grpc-id")
        );
        assert_eq!(dec.headers.get("x-forwarded-for").unwrap(), "192.168.1.1");
        assert_eq!(dec.headers.get("x-forwarded-proto").unwrap(), "https");
        assert_eq!(
            dec.headers.get("x-forwarded-host").unwrap(),
            "udp-grpc.internal"
        );
        assert_eq!(
            dec.headers.get("forwarded").unwrap(),
            "for=192.168.1.1;proto=https;by=10.0.0.1;host=\"udp-grpc.internal\""
        );
        assert_eq!(dec.headers.get("te").unwrap(), "trailers");
        assert_eq!(dec.headers.get("content-type").unwrap(), "application/grpc");

        push_lit(&mut buf, b"connection", b"keep-alive");
        assert!(decode_qpack_ingress(&buf, enrich).is_err());
    }

    #[test]
    fn prefixed_int_and_static_table() {
        assert_eq!(decode_prefixed_int(&[0xff, 0x00], 8), Some((255, 2)));
        assert_eq!(decode_prefixed_int(&[0xfe], 8), Some((254, 1)));
        assert_eq!(decode_prefixed_int(&[0x00], 0), None);
        assert_eq!(decode_prefixed_int(&[0x00], 9), None);

        let overflow = [
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
        ];
        assert_eq!(decode_prefixed_int(&overflow, 8), None);

        for (idx, &(name, val)) in STATIC_TABLE.iter().enumerate() {
            if name.starts_with(':') {
                assert!(STATIC_HEADER_NAMES[idx].is_none());
            } else {
                assert_eq!(STATIC_HEADER_NAMES[idx].as_ref().unwrap().as_str(), name);
            }
            assert_eq!(STATIC_HEADER_VALUES[idx].to_str().unwrap(), val);
        }
    }
}
