use std::collections::VecDeque;

use bytes::{BufMut, Bytes, BytesMut};
use http::header::{HeaderName, HeaderValue};
use http::{StatusCode, Uri};
use velda_core::memory::header::{
    DEFAULT_HEADER_CAPACITY, HeaderWorkspace, MAX_WIRE_HEADERS, X_REQUEST_ID, header_key,
};

use crate::proto::frame::H2ErrorCode;
use crate::proto::huffman::{decode_huffman_into, encode_huffman, encoded_huffman_len};

pub(crate) const DEFAULT_HEADER_TABLE_SIZE: usize = 4096;
const HPACK_SLAB_BYTES: usize = 16 * 1024;

#[rustfmt::skip]
static STATIC_TABLE: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

const STATIC_TABLE_KEYS: [u64; 61] = {
    let mut keys = [0u64; 61];
    let mut i = 0;
    while i < 61 {
        keys[i] = header_key(STATIC_TABLE[i].0.as_bytes());
        i += 1;
    }
    keys
};

const STATIC_TABLE_BITS: [u32; 61] = {
    let mut bits = [0u32; 61];
    let mut i = 0;
    while i < 61 {
        bits[i] = crate::headers::h2_bit_for_name_bytes(STATIC_TABLE[i].0.as_bytes());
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HpackError {
    pub code: H2ErrorCode,
    pub msg: &'static str,
}

impl std::fmt::Display for HpackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HPACK error ({:#x}): {}", self.code.0, self.msg)
    }
}

impl std::error::Error for HpackError {}

#[derive(Debug, Clone, Copy)]
pub struct H2ForwardingAddrs {
    pub peer_ip: u128,
    pub local_ip: u128,
    pub local_port_be: u16,
    pub is_tls: bool,
}

#[derive(Debug, Clone)]
pub struct H2IngressEnrich {
    pub request_id: HeaderValue,
    pub forwarding: Option<H2ForwardingAddrs>,
}

#[derive(Debug, Clone)]
pub struct DecodedH2Headers {
    pub method: Option<velda_core::HttpMethod>,
    pub uri: Option<Uri>,
    pub status: Option<StatusCode>,
    pub headers: HeaderWorkspace,
    pub declared_content_length: Option<u64>,
    pub has_scheme: bool,
    pub pseudo_order: u8,
    pub wire_traits: u64,
}

impl Default for DecodedH2Headers {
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
            wire_traits: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct DynamicEntry {
    key_hash: u64,
    h2_bit: u32,
    name: Bytes,
    value: Bytes,
    hname: Option<HeaderName>,
    hval: Option<HeaderValue>,
    wire_size: usize,
}

#[derive(Debug, Clone)]
struct HpackDynamicTable {
    entries: VecDeque<DynamicEntry>,
    size: usize,
    max_size: usize,
}

impl HpackDynamicTable {
    fn new(max_size: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            size: 0,
            max_size,
        }
    }

    fn set_max_size(&mut self, new_max_size: usize) {
        self.max_size = new_max_size;
        while self.size > self.max_size {
            let Some(evicted) = self.entries.pop_back() else {
                self.size = 0;
                break;
            };
            self.size = self.size.saturating_sub(evicted.wire_size);
        }
    }

    fn insert(
        &mut self,
        name: Bytes,
        value: Bytes,
        hname: Option<HeaderName>,
        hval: Option<HeaderValue>,
        key_hash: u64,
    ) {
        let entry_size = name.len().saturating_add(value.len()).saturating_add(32);
        if entry_size > self.max_size {
            self.entries.clear();
            self.size = 0;
            return;
        }
        while self.size + entry_size > self.max_size {
            let Some(evicted) = self.entries.pop_back() else {
                self.size = 0;
                break;
            };
            self.size = self.size.saturating_sub(evicted.wire_size);
        }
        self.entries.push_front(DynamicEntry {
            key_hash,
            h2_bit: crate::headers::h2_bit_for_name_bytes(&name),
            name,
            value,
            hname,
            hval,
            wire_size: entry_size,
        });
        self.size += entry_size;
    }

    #[inline]
    fn find(&self, name: &[u8], value: &[u8]) -> Option<(usize, bool)> {
        let mut name_only_match = None;
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.name.as_ref() == name {
                let hpack_idx = 62 + i;
                if entry.value.as_ref() == value {
                    return Some((hpack_idx, true));
                }
                if name_only_match.is_none() {
                    name_only_match = Some((hpack_idx, false));
                }
            }
        }
        name_only_match
    }
}

#[derive(Debug, Clone)]
pub struct HpackDecoder {
    table: HpackDynamicTable,
    protocol_max_table_size: usize,
    max_header_list_size: usize,
    slab: BytesMut,
}

impl Default for HpackDecoder {
    fn default() -> Self {
        Self::new(DEFAULT_HEADER_TABLE_SIZE, 64 * 1024)
    }
}

impl HpackDecoder {
    pub fn new(max_table_size: usize, max_header_list_size: usize) -> Self {
        Self {
            table: HpackDynamicTable::new(max_table_size),
            protocol_max_table_size: max_table_size,
            max_header_list_size,
            slab: BytesMut::with_capacity(HPACK_SLAB_BYTES),
        }
    }

    #[inline(always)]
    fn ensure_slab(&mut self, needed: usize) {
        if self.slab.capacity() < needed {
            self.slab.reserve(needed.max(HPACK_SLAB_BYTES));
        }
    }

    #[inline(always)]
    fn slab_copy(&mut self, src: &[u8]) -> Bytes {
        self.ensure_slab(src.len());
        self.slab.extend_from_slice(src);
        self.slab.split().freeze()
    }

    pub fn set_max_table_size(&mut self, max_table_size: usize) {
        self.protocol_max_table_size = max_table_size;
        if self.table.max_size > max_table_size {
            self.table.set_max_size(max_table_size);
        }
    }

    pub fn decode(&mut self, block: &[u8]) -> Result<DecodedH2Headers, HpackError> {
        self.decode_internal(block, None)
    }

    pub fn decode_ingress(
        &mut self,
        block: &[u8],
        enrich: H2IngressEnrich,
    ) -> Result<DecodedH2Headers, HpackError> {
        self.decode_internal(block, Some(enrich))
    }

    fn decode_internal(
        &mut self,
        mut slice: &[u8],
        enrich: Option<H2IngressEnrich>,
    ) -> Result<DecodedH2Headers, HpackError> {
        let mut decoded = DecodedH2Headers::default();
        let is_ingress = enrich.is_some();
        let forwarding = enrich.as_ref().and_then(|e| e.forwarding);
        let has_forwarding = forwarding.is_some();
        let mut rem_slots = MAX_WIRE_HEADERS;

        let mut peer_ip_buf = [0u8; 48];
        let mut peer_ip_len = 0usize;
        let mut xff_slot_idx: Option<usize> = None;
        let mut xff_chain: Vec<u8> = Vec::new();
        let mut h2_mask: u32 = crate::headers::H2_BIT_INDEXED;

        if let Some(meta) = enrich {
            h2_mask |= crate::headers::H2_BIT_X_REQUEST_ID;
            decoded
                .headers
                .push_prehashed_bypass(KEY_X_REQUEST_ID, X_REQUEST_ID, meta.request_id);
            if let Some(fwd) = meta.forwarding {
                let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(fwd.peer_ip);
                let len = ip_len.min(peer_ip_buf.len());
                peer_ip_buf[..len].copy_from_slice(&ip_buf[..len]);
                peer_ip_len = len;

                let proto = if fwd.is_tls {
                    HeaderValue::from_static("https")
                } else {
                    HeaderValue::from_static("http")
                };

                if let Ok(ip_val) =
                    HeaderValue::from_maybe_shared(self.slab_copy(&peer_ip_buf[..len]))
                {
                    decoded
                        .headers
                        .push_prehashed(KEY_X_REAL_IP, X_REAL_IP, ip_val.clone());
                    xff_slot_idx = Some(decoded.headers.len());
                    decoded
                        .headers
                        .push_prehashed(KEY_X_FORWARDED_FOR, X_FORWARDED_FOR, ip_val);
                }
                decoded
                    .headers
                    .push_prehashed(KEY_X_FORWARDED_PROTO, X_FORWARDED_PROTO, proto);
                decoded.headers.push_prehashed(
                    KEY_X_FORWARDED_PORT,
                    X_FORWARDED_PORT,
                    HeaderValue::from(u16::from_be(fwd.local_port_be)),
                );
                rem_slots -= 7;
            } else {
                rem_slots -= 1;
            }
        }

        let mut saw_regular_header = false;
        let mut allow_table_size_update = true;
        let mut header_list_bytes = 0usize;
        let mut pseudo_mask = 0u8;
        let mut pseudo_seq = [0u8; 4];
        let mut pseudo_seq_len = 0usize;
        let mut raw_path: Option<Bytes> = None;
        let mut raw_authority: Option<Bytes> = None;
        let mut raw_scheme: Option<Bytes> = None;

        while !slice.is_empty() {
            let first = slice[0];

            if (first & 0x80) != 0 {
                allow_table_size_update = false;
                let (idx, consumed) = decode_prefixed_int(slice, 7).ok_or(HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "malformed HPACK indexed field integer",
                })?;
                slice = &slice[consumed..];

                let idx_usize = usize::try_from(idx).map_err(|_| HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "HPACK index overflow",
                })?;
                let resolved = self.resolve_indexed(idx_usize)?;
                header_list_bytes = account_header_size(
                    header_list_bytes,
                    resolved.wire_size,
                    self.max_header_list_size,
                )?;

                apply_resolved_header(
                    resolved,
                    is_ingress,
                    has_forwarding,
                    &mut saw_regular_header,
                    &mut pseudo_mask,
                    &mut pseudo_seq,
                    &mut pseudo_seq_len,
                    &mut h2_mask,
                    &mut rem_slots,
                    &mut decoded,
                    &mut xff_chain,
                    &mut raw_path,
                    &mut raw_authority,
                    &mut raw_scheme,
                )?;
            } else if (first & 0xc0) == 0x40 {
                allow_table_size_update = false;
                let (name_idx, consumed) = decode_prefixed_int(slice, 6).ok_or(HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "malformed HPACK incremental-indexing integer",
                })?;
                slice = &slice[consumed..];

                let (name_bytes, name_key, h2_bit, pre_hname) =
                    self.decode_name_spec(name_idx, &mut slice)?;
                let val_bytes = self.decode_hpack_string(&mut slice)?;
                let wire_size = name_bytes
                    .len()
                    .saturating_add(val_bytes.len())
                    .saturating_add(32);
                header_list_bytes =
                    account_header_size(header_list_bytes, wire_size, self.max_header_list_size)?;

                let pre_hval = (!name_bytes.starts_with(b":"))
                    .then(|| HeaderValue::from_maybe_shared(val_bytes.clone()).ok())
                    .flatten();
                self.table.insert(
                    name_bytes.clone(),
                    val_bytes.clone(),
                    pre_hname.clone(),
                    pre_hval.clone(),
                    name_key,
                );

                let resolved = ResolvedHeader {
                    key_hash: name_key,
                    h2_bit,
                    name_bytes,
                    val_bytes,
                    hname: pre_hname,
                    hval: pre_hval,
                    wire_size,
                };
                apply_resolved_header(
                    resolved,
                    is_ingress,
                    has_forwarding,
                    &mut saw_regular_header,
                    &mut pseudo_mask,
                    &mut pseudo_seq,
                    &mut pseudo_seq_len,
                    &mut h2_mask,
                    &mut rem_slots,
                    &mut decoded,
                    &mut xff_chain,
                    &mut raw_path,
                    &mut raw_authority,
                    &mut raw_scheme,
                )?;
            } else if (first & 0xe0) == 0x20 {
                if !allow_table_size_update {
                    return Err(HpackError {
                        code: H2ErrorCode::COMPRESSION_ERROR,
                        msg: "dynamic table size update after header field",
                    });
                }
                let (new_size_u64, consumed) = decode_prefixed_int(slice, 5).ok_or(HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "malformed HPACK dynamic table size update",
                })?;
                slice = &slice[consumed..];

                let new_size = usize::try_from(new_size_u64).map_err(|_| HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "dynamic table size overflow",
                })?;
                if new_size > self.protocol_max_table_size {
                    return Err(HpackError {
                        code: H2ErrorCode::COMPRESSION_ERROR,
                        msg: "dynamic table size exceeds SETTINGS_HEADER_TABLE_SIZE",
                    });
                }
                self.table.set_max_size(new_size);
            } else {
                allow_table_size_update = false;
                let (name_idx, consumed) = decode_prefixed_int(slice, 4).ok_or(HpackError {
                    code: H2ErrorCode::COMPRESSION_ERROR,
                    msg: "malformed HPACK literal integer",
                })?;
                slice = &slice[consumed..];

                let (name_bytes, name_key, h2_bit, pre_hname) =
                    self.decode_name_spec(name_idx, &mut slice)?;
                let val_bytes = self.decode_hpack_string(&mut slice)?;
                let wire_size = name_bytes
                    .len()
                    .saturating_add(val_bytes.len())
                    .saturating_add(32);
                header_list_bytes =
                    account_header_size(header_list_bytes, wire_size, self.max_header_list_size)?;

                let resolved = ResolvedHeader {
                    key_hash: name_key,
                    h2_bit,
                    name_bytes,
                    val_bytes,
                    hname: pre_hname,
                    hval: None,
                    wire_size,
                };
                apply_resolved_header(
                    resolved,
                    is_ingress,
                    has_forwarding,
                    &mut saw_regular_header,
                    &mut pseudo_mask,
                    &mut pseudo_seq,
                    &mut pseudo_seq_len,
                    &mut h2_mask,
                    &mut rem_slots,
                    &mut decoded,
                    &mut xff_chain,
                    &mut raw_path,
                    &mut raw_authority,
                    &mut raw_scheme,
                )?;
            }
        }

        decoded.pseudo_order = velda_core::bitfield::encode_pseudo_order(
            &pseudo_seq[..pseudo_seq_len.min(pseudo_seq.len())],
        );
        decoded.has_scheme = raw_scheme.is_some();

        if let Some(path) = raw_path {
            let uri_bytes = if let (Some(scheme), Some(auth)) = (raw_scheme, raw_authority) {
                let total_len = scheme.len() + 3 + auth.len() + path.len();
                self.ensure_slab(total_len);
                self.slab.extend_from_slice(&scheme);
                self.slab.extend_from_slice(b"://");
                self.slab.extend_from_slice(&auth);
                self.slab.extend_from_slice(&path);
                self.slab.split().freeze()
            } else {
                path
            };
            let u = Uri::from_maybe_shared(uri_bytes).map_err(|_| HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "invalid :path or authority URI in HTTP/2 headers",
            })?;
            decoded.uri = Some(u);
        } else if let Some(auth) = raw_authority {
            let u = Uri::from_maybe_shared(auth).map_err(|_| HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "invalid :authority URI in HTTP/2 headers",
            })?;
            decoded.uri = Some(u);
        }

        if let Some(fwd) = forwarding {
            if let Some(idx) = xff_slot_idx
                && !xff_chain.is_empty()
                && peer_ip_len > 0
            {
                xff_chain.extend_from_slice(b", ");
                xff_chain.extend_from_slice(&peer_ip_buf[..peer_ip_len]);
                if let Ok(comb_val) = HeaderValue::from_maybe_shared(Bytes::from(xff_chain)) {
                    decoded.headers.set_value_at(idx, comb_val);
                }
            }

            let host_hdr = if (h2_mask & crate::headers::H2_BIT_HOST) != 0 {
                decoded
                    .headers
                    .get_prehashed(&crate::headers::H2_KEY_HOST)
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

            if let Some(h) = host_str {
                let hv = if let Some(ref existing) = host_hdr {
                    Ok(existing.clone())
                } else {
                    HeaderValue::from_maybe_shared(self.slab_copy(h.as_bytes()))
                };
                if let Ok(hv) = hv {
                    decoded
                        .headers
                        .push_prehashed(KEY_X_FORWARDED_HOST, X_FORWARDED_HOST, hv);
                }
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

            if fwd.is_tls {
                push(&mut rem, b";proto=https;by=");
            } else {
                push(&mut rem, b";proto=http;by=");
            }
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
                if !h_bytes.iter().any(|&b| b == b'"' || b == b'\\')
                    && rem.len() >= 8 + h_bytes.len()
                {
                    push(&mut rem, b";host=\"");
                    push(&mut rem, h_bytes);
                    push(&mut rem, b"\"");
                }
            }

            let written = 256 - rem.len();
            if let Some(fwd_bytes) = fwd_buf.get(..written)
                && let Ok(val) = HeaderValue::from_maybe_shared(self.slab_copy(fwd_bytes))
            {
                decoded
                    .headers
                    .push_prehashed(KEY_FORWARDED, FORWARDED, val);
            }
        }

        decoded.headers.set_proto_mask(h2_mask);
        Ok(decoded)
    }

    fn resolve_indexed(&self, idx: usize) -> Result<ResolvedHeader, HpackError> {
        if idx == 0 {
            return Err(HpackError {
                code: H2ErrorCode::COMPRESSION_ERROR,
                msg: "HPACK index 0 is illegal",
            });
        }
        if idx <= STATIC_TABLE.len() {
            let t_idx = idx - 1;
            let (name, val) = STATIC_TABLE[t_idx];
            let is_pseudo = name.starts_with(':');
            let hname = (!is_pseudo).then(|| HeaderName::from_static(name));
            let hval = (!is_pseudo).then(|| HeaderValue::from_static(val));
            let wire_size = name.len() + val.len() + 32;
            return Ok(ResolvedHeader {
                key_hash: STATIC_TABLE_KEYS[t_idx],
                h2_bit: STATIC_TABLE_BITS[t_idx],
                name_bytes: Bytes::from_static(name.as_bytes()),
                val_bytes: Bytes::from_static(val.as_bytes()),
                hname,
                hval,
                wire_size,
            });
        }
        let dyn_idx = idx - STATIC_TABLE.len() - 1;
        let entry = self.table.entries.get(dyn_idx).ok_or(HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "HPACK dynamic table index out of bounds",
        })?;
        Ok(ResolvedHeader {
            key_hash: entry.key_hash,
            h2_bit: entry.h2_bit,
            name_bytes: entry.name.clone(),
            val_bytes: entry.value.clone(),
            hname: entry.hname.clone(),
            hval: entry.hval.clone(),
            wire_size: entry.wire_size,
        })
    }

    fn decode_name_spec(
        &mut self,
        name_idx: u64,
        slice: &mut &[u8],
    ) -> Result<(Bytes, u64, u32, Option<HeaderName>), HpackError> {
        if name_idx == 0 {
            let name_bytes = self.decode_hpack_string(slice)?;
            if name_bytes.iter().any(|b| b.is_ascii_uppercase()) {
                return Err(HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "HTTP/2 header name contains uppercase ASCII",
                });
            }
            let hname = (!name_bytes.starts_with(b":"))
                .then(|| HeaderName::from_bytes(&name_bytes).ok())
                .flatten();
            if !name_bytes.starts_with(b":") && hname.is_none() {
                return Err(HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "invalid HTTP/2 header field name",
                });
            }
            let key_hash = header_key(&name_bytes);
            let h2_bit = crate::headers::h2_bit_for_name_bytes(&name_bytes);
            return Ok((name_bytes, key_hash, h2_bit, hname));
        }

        let idx_usize = usize::try_from(name_idx).map_err(|_| HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "HPACK name index overflow",
        })?;
        if idx_usize <= STATIC_TABLE.len() {
            let t_idx = idx_usize - 1;
            let (name, _) = STATIC_TABLE[t_idx];
            let hname = (!name.starts_with(':')).then(|| HeaderName::from_static(name));
            return Ok((
                Bytes::from_static(name.as_bytes()),
                STATIC_TABLE_KEYS[t_idx],
                STATIC_TABLE_BITS[t_idx],
                hname,
            ));
        }
        let dyn_idx = idx_usize - STATIC_TABLE.len() - 1;
        let entry = self.table.entries.get(dyn_idx).ok_or(HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "HPACK dynamic name index out of bounds",
        })?;
        Ok((
            entry.name.clone(),
            entry.key_hash,
            entry.h2_bit,
            entry.hname.clone(),
        ))
    }

    #[inline]
    fn decode_hpack_string(&mut self, slice: &mut &[u8]) -> Result<Bytes, HpackError> {
        let &first = slice.first().ok_or(HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "truncated HPACK string length",
        })?;
        let is_huffman = (first & 0x80) != 0;
        let (str_len_u64, consumed) = decode_prefixed_int(slice, 7).ok_or(HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "malformed HPACK string length",
        })?;
        let len = usize::try_from(str_len_u64).map_err(|_| HpackError {
            code: H2ErrorCode::COMPRESSION_ERROR,
            msg: "HPACK string length overflow",
        })?;
        let rest = &slice[consumed..];
        let Some((raw, tail)) = rest.split_at_checked(len) else {
            return Err(HpackError {
                code: H2ErrorCode::COMPRESSION_ERROR,
                msg: "truncated HPACK string payload",
            });
        };
        *slice = tail;

        if is_huffman {
            let max_out = raw.len().saturating_mul(2);
            self.ensure_slab(max_out);
            decode_huffman_into(raw, &mut self.slab).ok_or(HpackError {
                code: H2ErrorCode::COMPRESSION_ERROR,
                msg: "invalid HPACK Huffman string",
            })?;
            Ok(self.slab.split().freeze())
        } else {
            Ok(self.slab_copy(raw))
        }
    }
}

struct ResolvedHeader {
    key_hash: u64,
    h2_bit: u32,
    name_bytes: Bytes,
    val_bytes: Bytes,
    hname: Option<HeaderName>,
    hval: Option<HeaderValue>,
    wire_size: usize,
}

#[inline]
fn account_header_size(current: usize, entry: usize, limit: usize) -> Result<usize, HpackError> {
    let next = current.saturating_add(entry);
    if next > limit {
        return Err(HpackError {
            code: H2ErrorCode::ENHANCE_YOUR_CALM,
            msg: "decoded header list exceeds max_header_list_size",
        });
    }
    Ok(next)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn apply_resolved_header(
    resolved: ResolvedHeader,
    is_ingress: bool,
    has_forwarding: bool,
    saw_regular_header: &mut bool,
    pseudo_mask: &mut u8,
    pseudo_seq: &mut [u8; 4],
    pseudo_seq_len: &mut usize,
    h2_mask: &mut u32,
    rem_slots: &mut usize,
    decoded: &mut DecodedH2Headers,
    xff_chain: &mut Vec<u8>,
    raw_path: &mut Option<Bytes>,
    raw_authority: &mut Option<Bytes>,
    raw_scheme: &mut Option<Bytes>,
) -> Result<(), HpackError> {
    if resolved.name_bytes.starts_with(b":") {
        if *saw_regular_header {
            return Err(HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "pseudo-header appeared after regular header",
            });
        }
        match resolved.name_bytes.as_ref() {
            b":method" => {
                if (*pseudo_mask & 0x01) != 0 {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "duplicate :method pseudo-header",
                    });
                }
                *pseudo_mask |= 0x01;
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_METHOD;
                    *pseudo_seq_len += 1;
                }
                decoded.method = Some(
                    velda_core::HttpMethod::from_bytes_strict(&resolved.val_bytes).ok_or(
                        HpackError {
                            code: H2ErrorCode::PROTOCOL_ERROR,
                            msg: "invalid or unsupported :method pseudo-header",
                        },
                    )?,
                );
            }
            b":path" => {
                if (*pseudo_mask & 0x02) != 0 || resolved.val_bytes.is_empty() {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "invalid or duplicate :path pseudo-header",
                    });
                }
                *pseudo_mask |= 0x02;
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_PATH;
                    *pseudo_seq_len += 1;
                }
                if std::str::from_utf8(&resolved.val_bytes).is_err() {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "non-UTF8 :path pseudo-header",
                    });
                }
                *raw_path = Some(resolved.val_bytes);
            }
            b":scheme" => {
                if (*pseudo_mask & 0x04) != 0 {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "duplicate :scheme pseudo-header",
                    });
                }
                *pseudo_mask |= 0x04;
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_SCHEME;
                    *pseudo_seq_len += 1;
                }
                if std::str::from_utf8(&resolved.val_bytes).is_err() {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "non-UTF8 :scheme pseudo-header",
                    });
                }
                *raw_scheme = Some(resolved.val_bytes);
            }
            b":authority" => {
                if (*pseudo_mask & 0x08) != 0 {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "duplicate :authority pseudo-header",
                    });
                }
                *pseudo_mask |= 0x08;
                if *pseudo_seq_len < 4 {
                    pseudo_seq[*pseudo_seq_len] = velda_core::bitfield::PSEUDO_AUTHORITY;
                    *pseudo_seq_len += 1;
                }
                if std::str::from_utf8(&resolved.val_bytes).is_err() {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "non-UTF8 :authority pseudo-header",
                    });
                }
                *raw_authority = Some(resolved.val_bytes.clone());
                if let Ok(hv) = HeaderValue::from_maybe_shared(resolved.val_bytes)
                    && (*h2_mask & crate::headers::H2_BIT_HOST) == 0
                {
                    let next = rem_slots.checked_sub(1).ok_or(HpackError {
                        code: H2ErrorCode::ENHANCE_YOUR_CALM,
                        msg: "header count exceeds MAX_WIRE_HEADERS",
                    })?;
                    *rem_slots = next;
                    *h2_mask |= crate::headers::H2_BIT_HOST;
                    decoded
                        .headers
                        .push_prehashed(KEY_HOST, http::header::HOST, hv);
                }
            }
            b":status" => {
                if (*pseudo_mask & 0x10) != 0 {
                    return Err(HpackError {
                        code: H2ErrorCode::PROTOCOL_ERROR,
                        msg: "duplicate :status pseudo-header",
                    });
                }
                *pseudo_mask |= 0x10;
                let s = std::str::from_utf8(&resolved.val_bytes).map_err(|_| HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "non-UTF8 :status pseudo-header",
                })?;
                let code = s.parse::<u16>().map_err(|_| HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "invalid :status code",
                })?;
                let sc = StatusCode::from_u16(code).map_err(|_| HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "invalid :status range",
                })?;
                decoded.status = Some(sc);
            }
            _ => {
                return Err(HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "unknown HTTP/2 pseudo-header",
                });
            }
        }
        return Ok(());
    }

    *saw_regular_header = true;
    let Some(hname) = resolved.hname else {
        return Err(HpackError {
            code: H2ErrorCode::PROTOCOL_ERROR,
            msg: "invalid HTTP/2 header field name",
        });
    };

    if (resolved.key_hash == KEY_CONNECTION && hname == http::header::CONNECTION)
        || (resolved.key_hash == KEY_KEEP_ALIVE && hname.as_str() == "keep-alive")
        || (resolved.key_hash == KEY_PROXY_CONNECTION && hname.as_str() == "proxy-connection")
        || (resolved.key_hash == KEY_TRANSFER_ENCODING && hname == http::header::TRANSFER_ENCODING)
        || (resolved.key_hash == KEY_UPGRADE && hname == http::header::UPGRADE)
    {
        return Err(HpackError {
            code: H2ErrorCode::PROTOCOL_ERROR,
            msg: "forbidden connection-specific header in HTTP/2",
        });
    }

    if is_ingress {
        if resolved.key_hash == KEY_X_REQUEST_ID && hname == X_REQUEST_ID {
            return Ok(());
        }
        if has_forwarding {
            if resolved.key_hash == KEY_X_FORWARDED_FOR && hname == X_FORWARDED_FOR {
                if !xff_chain.is_empty() {
                    xff_chain.extend_from_slice(b", ");
                }
                xff_chain.extend_from_slice(&resolved.val_bytes);
                return Ok(());
            }
            if (resolved.key_hash == KEY_X_REAL_IP && hname == X_REAL_IP)
                || (resolved.key_hash == KEY_X_FORWARDED_PROTO && hname == X_FORWARDED_PROTO)
                || (resolved.key_hash == KEY_X_FORWARDED_PORT && hname == X_FORWARDED_PORT)
                || (resolved.key_hash == KEY_X_FORWARDED_HOST && hname == X_FORWARDED_HOST)
                || (resolved.key_hash == KEY_FORWARDED && hname == FORWARDED)
            {
                return Ok(());
            }
        }
    }

    let hval = match resolved.hval {
        Some(v) => v,
        None => HeaderValue::from_maybe_shared(resolved.val_bytes).map_err(|_| HpackError {
            code: H2ErrorCode::PROTOCOL_ERROR,
            msg: "invalid HTTP/2 header value bytes",
        })?,
    };

    if resolved.key_hash == KEY_TE
        && hname == http::header::TE
        && !hval
            .to_str()
            .is_ok_and(|s| s.eq_ignore_ascii_case("trailers"))
    {
        return Err(HpackError {
            code: H2ErrorCode::PROTOCOL_ERROR,
            msg: "invalid TE header in HTTP/2 (only 'trailers' permitted)",
        });
    }

    if resolved.key_hash == KEY_HOST && hname == http::header::HOST {
        let host_str = hval.to_str().map_err(|_| HpackError {
            code: H2ErrorCode::PROTOCOL_ERROR,
            msg: "non-ASCII Host header in HTTP/2",
        })?;
        if let Some(auth_bytes) = raw_authority.as_deref() {
            if !host_str.as_bytes().eq_ignore_ascii_case(auth_bytes) {
                return Err(HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "HTTP/2 Host header mismatches :authority",
                });
            }
            return Ok(());
        }
        if (*h2_mask & crate::headers::H2_BIT_HOST) != 0 {
            return Err(HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "duplicate Host header in HTTP/2",
            });
        }
    }

    if hname == http::header::CONTENT_LENGTH {
        let cl_bytes = hval.as_bytes();
        if cl_bytes.is_empty() || !cl_bytes.iter().all(|b| b.is_ascii_digit()) {
            return Err(HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "invalid Content-Length header in HTTP/2",
            });
        }
        let parsed = std::str::from_utf8(cl_bytes)
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(HpackError {
                code: H2ErrorCode::PROTOCOL_ERROR,
                msg: "Content-Length integer overflow in HTTP/2",
            })?;
        if let Some(prev) = decoded.declared_content_length {
            if prev != parsed {
                return Err(HpackError {
                    code: H2ErrorCode::PROTOCOL_ERROR,
                    msg: "conflicting Content-Length headers in HTTP/2",
                });
            }
            return Ok(());
        }
        decoded.declared_content_length = Some(parsed);
    }

    let next = rem_slots.checked_sub(1).ok_or(HpackError {
        code: H2ErrorCode::ENHANCE_YOUR_CALM,
        msg: "header count exceeds MAX_WIRE_HEADERS",
    })?;
    *rem_slots = next;

    *h2_mask |= resolved.h2_bit;
    decoded
        .headers
        .push_prehashed(resolved.key_hash, hname, hval);
    Ok(())
}

#[derive(Debug, Clone)]
pub struct HpackEncoder {
    table: HpackDynamicTable,
    slab: BytesMut,
}

impl Default for HpackEncoder {
    fn default() -> Self {
        Self::new(DEFAULT_HEADER_TABLE_SIZE)
    }
}

impl HpackEncoder {
    pub fn new(peer_max_table_size: usize) -> Self {
        Self {
            table: HpackDynamicTable::new(peer_max_table_size),
            slab: BytesMut::with_capacity(4096),
        }
    }

    pub fn set_peer_max_table_size(&mut self, max_size: usize) {
        if self.table.max_size > max_size {
            self.table.set_max_size(max_size);
        }
    }

    pub fn encode_request(
        &mut self,
        method: &velda_core::HttpMethod,
        uri: &Uri,
        headers: &HeaderWorkspace,
        dst: &mut BytesMut,
    ) {
        match *method {
            velda_core::HttpMethod::Get => encode_prefixed_int(2, 7, 0x80, dst),
            velda_core::HttpMethod::Post => encode_prefixed_int(3, 7, 0x80, dst),
            _ => self.encode_pair(b":method", method.as_bytes(), dst),
        }

        let scheme = uri.scheme_str().unwrap_or("https");
        match scheme {
            "http" => encode_prefixed_int(6, 7, 0x80, dst),
            "https" => encode_prefixed_int(7, 7, 0x80, dst),
            _ => self.encode_pair(b":scheme", scheme.as_bytes(), dst),
        }

        if *method != velda_core::HttpMethod::Connect {
            let path = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
            match path {
                "/" => encode_prefixed_int(4, 7, 0x80, dst),
                "/index.html" => encode_prefixed_int(5, 7, 0x80, dst),
                _ => self.encode_pair(b":path", path.as_bytes(), dst),
            }
        }

        if let Some(auth) = uri.authority() {
            self.encode_pair(b":authority", auth.as_str().as_bytes(), dst);
        } else if crate::headers::h2_has_bit(headers.proto_mask(), crate::headers::H2_BIT_HOST)
            && let Some(host) = headers.get_prehashed(&crate::headers::H2_KEY_HOST)
        {
            self.encode_pair(b":authority", host.as_bytes(), dst);
        }

        self.encode_workspace_headers(headers, true, dst);
    }

    pub fn encode_response(
        &mut self,
        status: StatusCode,
        headers: &HeaderWorkspace,
        dst: &mut BytesMut,
    ) {
        let static_idx = match status.as_u16() {
            200 => Some(8),
            204 => Some(9),
            206 => Some(10),
            304 => Some(11),
            400 => Some(12),
            404 => Some(13),
            500 => Some(14),
            _ => None,
        };
        if let Some(idx) = static_idx {
            encode_prefixed_int(idx, 7, 0x80, dst);
        } else {
            self.encode_pair(b":status", status.as_str().as_bytes(), dst);
        }

        self.encode_workspace_headers(headers, false, dst);
    }

    pub fn encode_trailers(&mut self, trailers: &HeaderWorkspace, dst: &mut BytesMut) {
        self.encode_workspace_headers(trailers, false, dst);
    }

    fn encode_workspace_headers(
        &mut self,
        headers: &HeaderWorkspace,
        skip_host: bool,
        dst: &mut BytesMut,
    ) {
        let mask = headers.proto_mask();
        let indexed = crate::headers::h2_is_indexed(mask);
        let fast_clean = indexed && (mask & crate::headers::H2_DISALLOWED_MASK) == 0;
        let check_host = skip_host && (!indexed || (mask & crate::headers::H2_BIT_HOST) != 0);

        for (name, val) in headers.iter() {
            let s = name.as_str();
            if !fast_clean && s.starts_with(':') {
                continue;
            }
            if check_host && name == http::header::HOST {
                continue;
            }
            if !fast_clean && crate::headers::is_disallowed_h2_header(name, val) {
                continue;
            }
            self.encode_pair(s.as_bytes(), val.as_bytes(), dst);
        }
    }

    pub fn encode_pair(&mut self, name: &[u8], value: &[u8], dst: &mut BytesMut) {
        let static_hit = lookup_static_for_encode(name, value);
        if let Some((idx, true)) = static_hit {
            encode_prefixed_int(idx as u64, 7, 0x80, dst);
            return;
        }
        let dyn_hit = self.table.find(name, value);
        if let Some((dyn_idx, true)) = dyn_hit {
            encode_prefixed_int(dyn_idx as u64, 7, 0x80, dst);
            return;
        }

        let name_idx = static_hit
            .map(|(i, _)| i)
            .or_else(|| dyn_hit.map(|(i, _)| i));

        let entry_size = name.len().saturating_add(value.len()).saturating_add(32);
        let should_index = entry_size <= self.table.max_size
            && name != b"authorization"
            && name != b"cookie"
            && name != b"set-cookie";

        let (prefix_bits, prefix_mask) = if should_index { (6, 0x40) } else { (4, 0x00) };

        if let Some(idx) = name_idx {
            encode_prefixed_int(idx as u64, prefix_bits, prefix_mask, dst);
        } else {
            encode_prefixed_int(0, prefix_bits, prefix_mask, dst);
            encode_hpack_string(name, dst);
        }
        encode_hpack_string(value, dst);

        if should_index {
            let hname = (!name.starts_with(b":"))
                .then(|| HeaderName::from_bytes(name).ok())
                .flatten();
            let key_hash = header_key(name);
            let need = name.len().saturating_add(value.len());
            if self.slab.capacity() < need {
                self.slab.reserve(need.max(4096));
            }
            self.slab.extend_from_slice(name);
            let name_b = self.slab.split().freeze();
            self.slab.extend_from_slice(value);
            let val_b = self.slab.split().freeze();
            self.table.insert(name_b, val_b, hname, None, key_hash);
        }
    }
}

#[inline]
pub(crate) fn encode_stateless_status(status: StatusCode, dst: &mut BytesMut) {
    let static_idx = match status.as_u16() {
        200 => Some(8),
        204 => Some(9),
        206 => Some(10),
        304 => Some(11),
        400 => Some(12),
        404 => Some(13),
        500 => Some(14),
        _ => None,
    };
    if let Some(idx) = static_idx {
        encode_prefixed_int(idx, 7, 0x80, dst);
    } else {
        encode_prefixed_int(8, 4, 0x00, dst);
        encode_hpack_string(status.as_str().as_bytes(), dst);
    }
}

#[inline]
pub(crate) fn encode_stateless_literal(name: &[u8], value: &[u8], dst: &mut BytesMut) {
    if let Some((idx, exact)) = lookup_static_for_encode(name, value) {
        if exact {
            encode_prefixed_int(idx as u64, 7, 0x80, dst);
            return;
        }
        encode_prefixed_int(idx as u64, 4, 0x00, dst);
    } else {
        encode_prefixed_int(0, 4, 0x00, dst);
        encode_hpack_string(name, dst);
    }
    encode_hpack_string(value, dst);
}

#[inline]
fn lookup_static_for_encode(name: &[u8], value: &[u8]) -> Option<(usize, bool)> {
    let mut name_only = None;
    for (idx, &(s_name, s_val)) in STATIC_TABLE.iter().enumerate() {
        if s_name.as_bytes() == name {
            let hpack_idx = idx + 1;
            if s_val.as_bytes() == value {
                return Some((hpack_idx, true));
            }
            if name_only.is_none() {
                name_only = Some((hpack_idx, false));
            }
        }
    }
    name_only
}

#[inline]
fn decode_prefixed_int(slice: &[u8], prefix_bits: u8) -> Option<(u64, usize)> {
    if !(1..=8).contains(&prefix_bits) {
        return None;
    }
    let &first_byte = slice.first()?;
    let max_prefix = (1u64 << prefix_bits) - 1;
    let first = (first_byte & (max_prefix as u8)) as u64;
    if first < max_prefix {
        return Some((first, 1));
    }
    let mut val = first;
    let mut m = 0u32;
    for (offset, &b) in slice[1..].iter().enumerate() {
        let added = ((b & 0x7f) as u64).checked_shl(m)?;
        val = val.checked_add(added)?;
        if (b & 0x80) == 0 {
            return Some((val, offset + 2));
        }
        m += 7;
        if m >= 63 {
            return None;
        }
    }
    None
}

#[inline]
fn encode_prefixed_int(val: u64, prefix_bits: u8, first_byte_prefix: u8, dst: &mut BytesMut) {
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
fn encode_hpack_string(raw: &[u8], dst: &mut BytesMut) {
    let huff_len = encoded_huffman_len(raw);
    if huff_len < raw.len() {
        encode_prefixed_int(huff_len as u64, 7, 0x80, dst);
        encode_huffman(raw, dst);
    } else {
        encode_prefixed_int(raw.len() as u64, 7, 0x00, dst);
        dst.put_slice(raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hpack_codec() {
        assert_eq!(decode_prefixed_int(&[0xFF, 0x00], 8), Some((255, 2)));
        assert_eq!(decode_prefixed_int(&[0xFF, 0x80, 0x01], 8), Some((383, 3)));
        assert_eq!(decode_prefixed_int(&[0x7F], 0), None);

        let mut dec = HpackDecoder::default();
        let req1: [u8; 17] = [
            0x82, 0x86, 0x84, 0x41, 0x8c, 0xf1, 0xe3, 0xc2, 0xe5, 0xf2, 0x3a, 0x6b, 0xa0, 0xab,
            0x90, 0xf4, 0xff,
        ];
        let out1 = dec.decode(&req1).unwrap();
        assert_eq!(out1.method, Some(velda_core::HttpMethod::Get));
        assert_eq!(out1.uri.unwrap().to_string(), "http://www.example.com/");
        assert_eq!(dec.table.size, 57);

        let req2: [u8; 12] = [
            0x82, 0x86, 0x84, 0xbe, 0x58, 0x86, 0xa8, 0xeb, 0x10, 0x64, 0x9c, 0xbf,
        ];
        let out2 = dec.decode(&req2).unwrap();
        assert_eq!(out2.headers.get("cache-control").unwrap(), "no-cache");
        assert_eq!(dec.table.entries.len(), 2);

        let mut enc = HpackEncoder::default();
        let mut dec2 = HpackDecoder::default();
        let mut ws = HeaderWorkspace::empty(4);
        ws.insert(
            HeaderName::from_static("x-custom-trace"),
            HeaderValue::from_static("trace-abc-123"),
        );
        ws.insert(
            http::header::CONNECTION,
            HeaderValue::from_static("keep-alive"),
        );
        ws.insert(http::header::TE, HeaderValue::from_static("trailers"));

        let mut buf = BytesMut::new();
        let uri: Uri = "https://api.velda.dev/v1/users?active=true"
            .parse()
            .unwrap();
        enc.encode_request(&velda_core::HttpMethod::Post, &uri, &ws, &mut buf);
        let first_len = buf.len();
        let out = dec2.decode(&buf).unwrap();
        assert_eq!(out.method, Some(velda_core::HttpMethod::Post));
        assert_eq!(out.headers.get("x-custom-trace").unwrap(), "trace-abc-123");
        assert!(out.headers.get("connection").is_none());
        assert_eq!(out.headers.get("te").unwrap(), "trailers");

        buf.clear();
        enc.encode_request(&velda_core::HttpMethod::Post, &uri, &ws, &mut buf);
        assert!(buf.len() < first_len);
        assert_eq!(
            dec2.decode(&buf)
                .unwrap()
                .headers
                .get("x-custom-trace")
                .unwrap(),
            "trace-abc-123"
        );

        let mut ev_enc = HpackEncoder::new(128);
        let mut ev_dec = HpackDecoder::new(128, 64 * 1024);
        for i in 0..8u32 {
            let mut ev_ws = HeaderWorkspace::empty(2);
            let val = format!("value-{i:04}-payload-for-eviction-testing");
            ev_ws.insert(
                HeaderName::from_bytes(format!("x-hdr-{i}").as_bytes()).unwrap(),
                HeaderValue::from_str(&val).unwrap(),
            );
            buf.clear();
            ev_enc.encode_response(StatusCode::OK, &ev_ws, &mut buf);
            let out = ev_dec.decode(&buf).unwrap();
            assert_eq!(
                out.headers.get(format!("x-hdr-{i}")).unwrap().as_bytes(),
                val.as_bytes()
            );
            assert!(ev_dec.table.size <= 128);
        }

        assert_eq!(
            dec.decode(&[0x80]).unwrap_err().code,
            H2ErrorCode::COMPRESSION_ERROR
        );
        assert_eq!(
            dec.decode(&[0x3f, 0xe2, 0x1f]).unwrap_err().code,
            H2ErrorCode::COMPRESSION_ERROR
        );
        assert_eq!(
            dec.decode(&[0x40, 0x01, b'a', 0x01, b'1', 0x82])
                .unwrap_err()
                .code,
            H2ErrorCode::PROTOCOL_ERROR
        );
    }

    #[test]
    fn hpack_ingress_enrich() {
        let mut enc = HpackEncoder::default();
        let mut dec = HpackDecoder::default();

        let mut client_ws = HeaderWorkspace::empty(8);
        client_ws.insert(
            HeaderName::from_static("x-request-id"),
            HeaderValue::from_static("spoofed-id"),
        );
        client_ws.insert(
            HeaderName::from_static("x-real-ip"),
            HeaderValue::from_static("1.2.3.4"),
        );
        client_ws.insert(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("203.0.113.5"),
        );
        client_ws.insert(http::header::TE, HeaderValue::from_static("gzip"));
        client_ws.insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );

        let mut wire = BytesMut::new();
        let uri: Uri = "https://edge.velda.internal/orders".parse().unwrap();
        enc.encode_request(&velda_core::HttpMethod::Post, &uri, &client_ws, &mut wire);

        let decoded = dec
            .decode_ingress(
                &wire,
                H2IngressEnrich {
                    request_id: HeaderValue::from_static("auth-h2-req-id"),
                    forwarding: Some(H2ForwardingAddrs {
                        peer_ip: velda_core::lut::ip::v4_to_u128(0xC0A8_010A),
                        local_ip: velda_core::lut::ip::v4_to_u128(0x0A00_0001),
                        local_port_be: 443u16.to_be(),
                        is_tls: true,
                    }),
                },
            )
            .unwrap();

        assert_eq!(
            decoded.headers.get("x-request-id").unwrap(),
            "auth-h2-req-id"
        );
        assert_eq!(decoded.headers.get("x-real-ip").unwrap(), "192.168.1.10");
        assert_eq!(
            decoded.headers.get("x-forwarded-for").unwrap(),
            "203.0.113.5, 192.168.1.10"
        );
        assert_eq!(decoded.headers.get("x-forwarded-proto").unwrap(), "https");
        assert_eq!(decoded.headers.get("x-forwarded-port").unwrap(), "443");
        assert_eq!(
            decoded.headers.get("x-forwarded-host").unwrap(),
            "edge.velda.internal"
        );
        assert_eq!(
            decoded.headers.get("forwarded").unwrap(),
            "for=192.168.1.10;proto=https;by=10.0.0.1;host=\"edge.velda.internal\""
        );
        assert!(decoded.headers.get("te").is_none());
        assert_eq!(
            decoded.headers.get("content-type").unwrap(),
            "application/json"
        );
    }
}
