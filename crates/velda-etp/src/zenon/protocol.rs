use std::num::NonZeroU32;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ring::digest::{SHA256, digest};
use ring::hmac;
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};

pub const ALPN_ZENON_NATIVE: &[u8] = b"zenon-native/1";
pub const ZNW1_MAGIC: u32 = 0x5A4E_5731;
pub const ZNW1_HEADER_SIZE: usize = 32;
pub const ZNW1_MAX_FRAME_BYTES: usize = 32 * 1024;
pub const ZNW1_MAX_PAYLOAD: usize = ZNW1_MAX_FRAME_BYTES - ZNW1_HEADER_SIZE;

pub const CLIENT_VERSION: u16 = 1;
pub const CLIENT_CAPABILITIES: u32 = 0x0000_0007;

pub const AUTH_REQUIRED_NONE: u8 = 0;
pub const AUTH_REQUIRED_PASSWORD: u8 = 1;
pub const AUTH_REQUIRED_SCRAM: u8 = 2;
pub const AUTH_REQUIRED_CERT_IDENTITY: u8 = 3;

const HELLO_ACK_SIZE: usize = 33;

const _: () = assert!(std::mem::size_of::<NativeFrameHeader>() == ZNW1_HEADER_SIZE);

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeOp {
    Hello = 1,
    AuthScramStart = 2,
    AuthScramContinue = 3,
    AuthPassword = 4,
    Query = 5,
    Prepare = 6,
    ExecPrepared = 7,
    BeginTx = 8,
    CommitTx = 9,
    RollbackTx = 10,
    BatchExec = 11,
    ChunkData = 12,
    CreditAck = 13,
    TopologyHint = 14,
    Ping = 15,
    Close = 16,
    OkAck = 17,
    ErrorResp = 18,
}

impl NativeOp {
    #[inline(always)]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            1 => Some(Self::Hello),
            2 => Some(Self::AuthScramStart),
            3 => Some(Self::AuthScramContinue),
            4 => Some(Self::AuthPassword),
            5 => Some(Self::Query),
            6 => Some(Self::Prepare),
            7 => Some(Self::ExecPrepared),
            8 => Some(Self::BeginTx),
            9 => Some(Self::CommitTx),
            10 => Some(Self::RollbackTx),
            11 => Some(Self::BatchExec),
            12 => Some(Self::ChunkData),
            13 => Some(Self::CreditAck),
            14 => Some(Self::TopologyHint),
            15 => Some(Self::Ping),
            16 => Some(Self::Close),
            17 => Some(Self::OkAck),
            18 => Some(Self::ErrorResp),
            _ => None,
        }
    }
}

pub struct NativeFlags;

impl NativeFlags {
    pub const EOS: u8 = 1 << 0;
    pub const ERROR: u8 = 1 << 1;
    pub const COLUMNAR: u8 = 1 << 2;
    pub const CRC32C: u8 = 1 << 3;
    pub const READ_ONLY: u8 = 1 << 4;
}

// QUIRK: `tx_id` precedes `payload_len` for natural 8-byte alignment at offset 16 with zero padding.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeFrameHeader {
    pub magic: u32,
    pub stream_id: u32,
    pub ns_id: u32,
    pub op: u8,
    pub flags: u8,
    pub bucket_id: u16,
    pub tx_id: u64,
    pub payload_len: u32,
    pub crc32c: u32,
}

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse4.2"))))]
const CRC32C_POLY: u32 = 0x82F6_3B78;

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse4.2"))))]
const fn make_crc32c_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ CRC32C_POLY
            } else {
                crc >> 1
            };
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse4.2"))))]
static CRC32C_TABLE: [u32; 256] = make_crc32c_table();

#[inline]
pub fn crc32c(data: &[u8]) -> u32 {
    crc32c_append(0, data)
}

#[inline]
pub fn crc32c_append(initial: u32, data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        #[cfg(target_feature = "sse4.2")]
        {
            // SAFETY: target_feature = "sse4.2" is guaranteed at compile time.
            unsafe { crc32c_sse42(initial, data) }
        }
        #[cfg(not(target_feature = "sse4.2"))]
        {
            if std::arch::is_x86_feature_detected!("sse4.2") {
                // SAFETY: runtime feature check confirmed SSE4.2 support.
                return unsafe { crc32c_sse42(initial, data) };
            }
            crc32c_software(initial, data)
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        crc32c_software(initial, data)
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "sse4.2")]
unsafe fn crc32c_sse42(initial: u32, data: &[u8]) -> u32 {
    use std::arch::x86_64::{_mm_crc32_u8, _mm_crc32_u64};

    let mut crc = !initial as u64;
    let (chunks, remainder) = data.as_chunks::<8>();
    for chunk in chunks {
        crc = _mm_crc32_u64(crc, u64::from_le_bytes(*chunk));
    }
    let mut crc32 = crc as u32;
    for &b in remainder {
        crc32 = _mm_crc32_u8(crc32, b);
    }
    !crc32
}

#[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "sse4.2"))))]
pub(crate) fn crc32c_software(initial: u32, data: &[u8]) -> u32 {
    let mut crc = !initial;
    for &b in data {
        let idx = ((crc ^ (b as u32)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32C_TABLE[idx];
    }
    !crc
}

pub fn encode_znw1_header(
    hdr: &NativeFrameHeader,
    payload: &[u8],
    out_hdr: &mut [u8; ZNW1_HEADER_SIZE],
) {
    out_hdr[0..4].copy_from_slice(&ZNW1_MAGIC.to_le_bytes());
    out_hdr[4..8].copy_from_slice(&hdr.stream_id.to_le_bytes());
    out_hdr[8..12].copy_from_slice(&hdr.ns_id.to_le_bytes());
    out_hdr[12] = hdr.op;
    out_hdr[13] = hdr.flags;
    out_hdr[14..16].copy_from_slice(&hdr.bucket_id.to_le_bytes());
    out_hdr[16..24].copy_from_slice(&hdr.tx_id.to_le_bytes());
    out_hdr[24..28].copy_from_slice(&(payload.len() as u32).to_le_bytes());

    let csum = if (hdr.flags & NativeFlags::CRC32C) != 0 {
        crc32c_append(crc32c(&out_hdr[0..28]), payload)
    } else {
        0u32
    };
    out_hdr[28..32].copy_from_slice(&csum.to_le_bytes());
}

pub fn decode_znw1_header(buf: &[u8; ZNW1_HEADER_SIZE]) -> Option<NativeFrameHeader> {
    let magic = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if magic != ZNW1_MAGIC {
        return None;
    }
    let op = buf[12];
    NativeOp::from_u8(op)?;
    let payload_len = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]);
    if (payload_len as usize) > ZNW1_MAX_PAYLOAD {
        return None;
    }
    Some(NativeFrameHeader {
        magic,
        stream_id: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
        ns_id: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
        op,
        flags: buf[13],
        bucket_id: u16::from_le_bytes([buf[14], buf[15]]),
        tx_id: u64::from_le_bytes([
            buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23],
        ]),
        payload_len,
        crc32c: u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]),
    })
}

pub fn encode_znw1_frame(
    hdr: &NativeFrameHeader,
    payload: &[u8],
    out: &mut [u8],
) -> Result<usize, String> {
    if NativeOp::from_u8(hdr.op).is_none() {
        return Err(format!("invalid znw1 op: {}", hdr.op));
    }
    if payload.len() > ZNW1_MAX_PAYLOAD {
        return Err(format!(
            "znw1 payload {} exceeds max {}",
            payload.len(),
            ZNW1_MAX_PAYLOAD
        ));
    }
    let frame_len = ZNW1_HEADER_SIZE + payload.len();
    if out.len() < frame_len {
        return Err(format!(
            "znw1 output buffer {} smaller than frame {}",
            out.len(),
            frame_len
        ));
    }
    let hdr_out: &mut [u8; ZNW1_HEADER_SIZE] = (&mut out[..ZNW1_HEADER_SIZE])
        .try_into()
        .map_err(|_| "header slice size mismatch".to_string())?;
    encode_znw1_header(hdr, payload, hdr_out);
    out[ZNW1_HEADER_SIZE..frame_len].copy_from_slice(payload);
    Ok(frame_len)
}

pub fn decode_znw1_frame(buf: &[u8]) -> Result<(NativeFrameHeader, &[u8]), String> {
    if buf.len() < ZNW1_HEADER_SIZE {
        return Err(format!("truncated znw1 header: {} bytes", buf.len()));
    }
    let hdr_bytes: &[u8; ZNW1_HEADER_SIZE] = buf[..ZNW1_HEADER_SIZE]
        .try_into()
        .map_err(|_| "header slice size mismatch".to_string())?;
    let hdr = decode_znw1_header(hdr_bytes).ok_or_else(|| "invalid znw1 header".to_string())?;
    let frame_len = ZNW1_HEADER_SIZE + (hdr.payload_len as usize);
    if buf.len() < frame_len {
        return Err(format!(
            "truncated znw1 payload: need {frame_len}, got {}",
            buf.len()
        ));
    }
    let payload = &buf[ZNW1_HEADER_SIZE..frame_len];
    if (hdr.flags & NativeFlags::CRC32C) != 0 {
        let actual_crc = crc32c_append(crc32c(&buf[0..28]), payload);
        if actual_crc != hdr.crc32c {
            return Err(format!(
                "znw1 crc32c mismatch: expected 0x{:08X}, got 0x{actual_crc:08X}",
                hdr.crc32c
            ));
        }
    }
    Ok((hdr, payload))
}

fn encode_u16_str(s: &str, field: &str, out: &mut Vec<u8>) -> Result<(), String> {
    let len = u16::try_from(s.len()).map_err(|_| format!("{field} exceeds u16::MAX"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn decode_u16_str(buf: &[u8], cursor: &mut usize, field: &str) -> Result<String, String> {
    if *cursor + 2 > buf.len() {
        return Err(format!("truncated {field} length"));
    }
    let len = u16::from_le_bytes([buf[*cursor], buf[*cursor + 1]]) as usize;
    *cursor += 2;
    if *cursor + len > buf.len() {
        return Err(format!("truncated {field} bytes"));
    }
    let s = std::str::from_utf8(&buf[*cursor..*cursor + len])
        .map_err(|_| format!("invalid UTF-8 in {field}"))?
        .to_owned();
    *cursor += len;
    Ok(s)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloReq {
    pub client_version: u16,
    pub capabilities: u32,
    pub user: String,
    pub ns_name: String,
}

impl HelloReq {
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), String> {
        out.reserve(10 + self.user.len() + self.ns_name.len());
        out.extend_from_slice(&self.client_version.to_le_bytes());
        out.extend_from_slice(&self.capabilities.to_le_bytes());
        encode_u16_str(&self.user, "hello.user", out)?;
        encode_u16_str(&self.ns_name, "hello.ns_name", out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelloAck {
    pub server_version: u16,
    pub session_id: u64,
    pub ns_id: u32,
    pub max_streams: u16,
    pub topology_epoch: u64,
    pub identity_epoch: u64,
    pub auth_required: u8,
}

impl HelloAck {
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), String> {
        if self.auth_required > AUTH_REQUIRED_CERT_IDENTITY {
            return Err(format!(
                "invalid hello.auth_required: {}",
                self.auth_required
            ));
        }
        out.reserve(HELLO_ACK_SIZE);
        out.extend_from_slice(&self.server_version.to_le_bytes());
        out.extend_from_slice(&self.session_id.to_le_bytes());
        out.extend_from_slice(&self.ns_id.to_le_bytes());
        out.extend_from_slice(&self.max_streams.to_le_bytes());
        out.extend_from_slice(&self.topology_epoch.to_le_bytes());
        out.extend_from_slice(&self.identity_epoch.to_le_bytes());
        out.push(self.auth_required);
        Ok(())
    }

    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        if buf.len() != HELLO_ACK_SIZE {
            return Err(format!(
                "invalid HelloAck length: expected {HELLO_ACK_SIZE}, got {}",
                buf.len()
            ));
        }
        let auth_required = buf[32];
        if auth_required > AUTH_REQUIRED_CERT_IDENTITY {
            return Err(format!("invalid hello.auth_required: {auth_required}"));
        }
        Ok(Self {
            server_version: u16::from_le_bytes([buf[0], buf[1]]),
            session_id: u64::from_le_bytes([
                buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], buf[8], buf[9],
            ]),
            ns_id: u32::from_le_bytes([buf[10], buf[11], buf[12], buf[13]]),
            max_streams: u16::from_le_bytes([buf[14], buf[15]]),
            topology_epoch: u64::from_le_bytes([
                buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23],
            ]),
            identity_epoch: u64::from_le_bytes([
                buf[24], buf[25], buf[26], buf[27], buf[28], buf[29], buf[30], buf[31],
            ]),
            auth_required,
        })
    }
}

pub fn encode_prepare_req(sql: &str, out: &mut Vec<u8>) -> Result<(), String> {
    let len = u32::try_from(sql.len()).map_err(|_| "prepare.sql exceeds u32::MAX".to_string())?;
    out.reserve(4 + sql.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(sql.as_bytes());
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareAck {
    pub stmt_id: u32,
    pub param_count: u16,
    pub columns: Vec<WireColDesc>,
}

impl PrepareAck {
    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        if buf.len() < 8 {
            return Err("truncated PrepareAck".to_string());
        }
        let stmt_id = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let param_count = u16::from_le_bytes([buf[4], buf[5]]);
        let col_count = u16::from_le_bytes([buf[6], buf[7]]) as usize;
        let mut cursor = 8usize;
        let columns = decode_col_descs(buf, &mut cursor, col_count)?;
        if cursor != buf.len() {
            return Err("trailing bytes in PrepareAck".to_string());
        }
        Ok(Self {
            stmt_id,
            param_count,
            columns,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologyHintPayload {
    pub topology_epoch: u64,
    pub identity_epoch: u64,
    pub leader_node_id: u32,
    pub leader_native_addr: String,
}

impl TopologyHintPayload {
    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        if buf.len() < 20 {
            return Err("truncated TopologyHintPayload".to_string());
        }
        let topology_epoch = u64::from_le_bytes([
            buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
        ]);
        let identity_epoch = u64::from_le_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]);
        let leader_node_id = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
        let mut cursor = 20usize;
        let leader_native_addr = decode_u16_str(buf, &mut cursor, "topology.leader_native_addr")?;
        if cursor != buf.len() {
            return Err("trailing bytes in TopologyHintPayload".to_string());
        }
        Ok(Self {
            topology_epoch,
            identity_epoch,
            leader_node_id,
            leader_native_addr,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRespPayload {
    pub sqlstate: [u8; 5],
    pub code: u16,
    pub message: String,
}

impl ErrorRespPayload {
    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        if buf.len() < 7 {
            return Err("truncated ErrorRespPayload".to_string());
        }
        let sqlstate = [buf[0], buf[1], buf[2], buf[3], buf[4]];
        let code = u16::from_le_bytes([buf[5], buf[6]]);
        let mut cursor = 7usize;
        let message = decode_u16_str(buf, &mut cursor, "error.message")?;
        if cursor != buf.len() {
            return Err("trailing bytes in ErrorRespPayload".to_string());
        }
        Ok(Self {
            sqlstate,
            code,
            message,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OkAckPayload {
    pub rows_affected: u64,
    pub tx_id: u64,
    pub tag: String,
}

impl OkAckPayload {
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<(), String> {
        out.reserve(18 + self.tag.len());
        out.extend_from_slice(&self.rows_affected.to_le_bytes());
        out.extend_from_slice(&self.tx_id.to_le_bytes());
        encode_u16_str(&self.tag, "ok_ack.tag", out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, String> {
        if buf.len() < 16 {
            return Err("truncated OkAckPayload".to_string());
        }
        let rows_affected = u64::from_le_bytes([
            buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7],
        ]);
        let tx_id = u64::from_le_bytes([
            buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
        ]);
        let mut cursor = 16usize;
        let tag = decode_u16_str(buf, &mut cursor, "ok_ack.tag")?;
        if cursor != buf.len() {
            return Err("trailing bytes in OkAckPayload".to_string());
        }
        Ok(Self {
            rows_affected,
            tx_id,
            tag,
        })
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireColType {
    Null = 0,
    Bool = 1,
    Int64 = 2,
    Float64 = 3,
    Text = 4,
    Bytes = 5,
    Timestamp = 6,
}

impl WireColType {
    #[inline(always)]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Null),
            1 => Some(Self::Bool),
            2 => Some(Self::Int64),
            3 => Some(Self::Float64),
            4 => Some(Self::Text),
            5 => Some(Self::Bytes),
            6 => Some(Self::Timestamp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireColDesc {
    pub name: String,
    pub col_type: WireColType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WireValue {
    Null,
    Bool(bool),
    Int64(i64),
    Float64(f64),
    Text(String),
    Bytes(Vec<u8>),
    Timestamp(i64),
}

pub fn encode_col_descs(cols: &[WireColDesc], out: &mut Vec<u8>) -> Result<(), String> {
    for col in cols {
        let name_len = u16::try_from(col.name.len())
            .map_err(|_| "column name exceeds u16::MAX".to_string())?;
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(col.name.as_bytes());
        out.push(col.col_type as u8);
    }
    Ok(())
}

pub fn decode_col_descs(
    buf: &[u8],
    cursor: &mut usize,
    count: usize,
) -> Result<Vec<WireColDesc>, String> {
    if buf.len().saturating_sub(*cursor) < count.saturating_mul(3) {
        return Err("truncated column descriptors".to_string());
    }
    let mut cols = Vec::with_capacity(count);
    for _ in 0..count {
        if *cursor + 2 > buf.len() {
            return Err("truncated column name length".to_string());
        }
        let name_len = u16::from_le_bytes([buf[*cursor], buf[*cursor + 1]]) as usize;
        *cursor += 2;
        if *cursor + name_len + 1 > buf.len() {
            return Err("truncated column descriptor".to_string());
        }
        let name = std::str::from_utf8(&buf[*cursor..*cursor + name_len])
            .map_err(|_| "invalid UTF-8 column name".to_string())?
            .to_owned();
        *cursor += name_len;
        let col_type = WireColType::from_u8(buf[*cursor])
            .ok_or_else(|| format!("invalid WireColType tag: {}", buf[*cursor]))?;
        *cursor += 1;
        cols.push(WireColDesc { name, col_type });
    }
    Ok(cols)
}

fn encode_typed_value(
    col_type: WireColType,
    val: &WireValue,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    match (col_type, val) {
        (WireColType::Bool, WireValue::Bool(v)) => out.push(u8::from(*v)),
        (WireColType::Int64, WireValue::Int64(v)) => out.extend_from_slice(&v.to_le_bytes()),
        (WireColType::Float64, WireValue::Float64(v)) => {
            out.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        (WireColType::Timestamp, WireValue::Timestamp(v)) => {
            out.extend_from_slice(&v.to_le_bytes());
        }
        (WireColType::Text, WireValue::Text(s)) => {
            let len =
                u32::try_from(s.len()).map_err(|_| "text value exceeds u32::MAX".to_string())?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        (WireColType::Bytes, WireValue::Bytes(b)) => {
            let len =
                u32::try_from(b.len()).map_err(|_| "bytes value exceeds u32::MAX".to_string())?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(b);
        }
        _ => {
            return Err(format!("wire value mismatch for column type {col_type:?}"));
        }
    }
    Ok(())
}

fn decode_typed_value(
    col_type: WireColType,
    buf: &[u8],
    cursor: &mut usize,
) -> Result<WireValue, String> {
    match col_type {
        WireColType::Null => Ok(WireValue::Null),
        WireColType::Bool => {
            if *cursor >= buf.len() {
                return Err("truncated bool value".to_string());
            }
            let b = buf[*cursor];
            *cursor += 1;
            match b {
                0 => Ok(WireValue::Bool(false)),
                1 => Ok(WireValue::Bool(true)),
                _ => Err(format!("invalid bool byte: {b}")),
            }
        }
        WireColType::Int64 => {
            if *cursor + 8 > buf.len() {
                return Err("truncated i64 value".to_string());
            }
            let v = i64::from_le_bytes([
                buf[*cursor],
                buf[*cursor + 1],
                buf[*cursor + 2],
                buf[*cursor + 3],
                buf[*cursor + 4],
                buf[*cursor + 5],
                buf[*cursor + 6],
                buf[*cursor + 7],
            ]);
            *cursor += 8;
            Ok(WireValue::Int64(v))
        }
        WireColType::Float64 => {
            if *cursor + 8 > buf.len() {
                return Err("truncated f64 value".to_string());
            }
            let bits = u64::from_le_bytes([
                buf[*cursor],
                buf[*cursor + 1],
                buf[*cursor + 2],
                buf[*cursor + 3],
                buf[*cursor + 4],
                buf[*cursor + 5],
                buf[*cursor + 6],
                buf[*cursor + 7],
            ]);
            *cursor += 8;
            Ok(WireValue::Float64(f64::from_bits(bits)))
        }
        WireColType::Timestamp => {
            if *cursor + 8 > buf.len() {
                return Err("truncated timestamp value".to_string());
            }
            let v = i64::from_le_bytes([
                buf[*cursor],
                buf[*cursor + 1],
                buf[*cursor + 2],
                buf[*cursor + 3],
                buf[*cursor + 4],
                buf[*cursor + 5],
                buf[*cursor + 6],
                buf[*cursor + 7],
            ]);
            *cursor += 8;
            Ok(WireValue::Timestamp(v))
        }
        WireColType::Text => {
            if *cursor + 4 > buf.len() {
                return Err("truncated text length".to_string());
            }
            let len = u32::from_le_bytes([
                buf[*cursor],
                buf[*cursor + 1],
                buf[*cursor + 2],
                buf[*cursor + 3],
            ]) as usize;
            *cursor += 4;
            if *cursor + len > buf.len() {
                return Err("truncated text value".to_string());
            }
            let s = std::str::from_utf8(&buf[*cursor..*cursor + len])
                .map_err(|_| "invalid UTF-8 text value".to_string())?
                .to_owned();
            *cursor += len;
            Ok(WireValue::Text(s))
        }
        WireColType::Bytes => {
            if *cursor + 4 > buf.len() {
                return Err("truncated bytes length".to_string());
            }
            let len = u32::from_le_bytes([
                buf[*cursor],
                buf[*cursor + 1],
                buf[*cursor + 2],
                buf[*cursor + 3],
            ]) as usize;
            *cursor += 4;
            if *cursor + len > buf.len() {
                return Err("truncated bytes value".to_string());
            }
            let b = buf[*cursor..*cursor + len].to_vec();
            *cursor += len;
            Ok(WireValue::Bytes(b))
        }
    }
}

#[inline(always)]
fn parse_chunk_meta(payload: &[u8]) -> Option<(u16, u32, bool)> {
    let head = payload.get(0..7)?;
    let col_count = u16::from_le_bytes([head[0], head[1]]);
    let row_count = u32::from_le_bytes([head[2], head[3], head[4], head[5]]);
    let inc = head[6];
    if inc > 1 {
        return None;
    }
    Some((col_count, row_count, inc == 1))
}

pub fn encode_row_chunk(
    cols: &[WireColDesc],
    rows: &[Vec<WireValue>],
    include_schema: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let col_count =
        u16::try_from(cols.len()).map_err(|_| "column count exceeds u16::MAX".to_string())?;
    let row_count =
        u32::try_from(rows.len()).map_err(|_| "row count exceeds u32::MAX".to_string())?;

    out.extend_from_slice(&col_count.to_le_bytes());
    out.extend_from_slice(&row_count.to_le_bytes());
    out.push(u8::from(include_schema));
    if include_schema {
        encode_col_descs(cols, out)?;
    }

    let bitmap_len = cols.len().div_ceil(8);
    for row in rows {
        if row.len() != cols.len() {
            return Err(format!(
                "row width {} does not match schema width {}",
                row.len(),
                cols.len()
            ));
        }
        let bm_start = out.len();
        out.resize(bm_start + bitmap_len, 0);
        for (c, val) in row.iter().enumerate() {
            if matches!(val, WireValue::Null) {
                out[bm_start + (c >> 3)] |= 1u8 << (c & 7);
            }
        }
        for (col, val) in cols.iter().zip(row.iter()) {
            if !matches!(val, WireValue::Null) {
                encode_typed_value(col.col_type, val, out)?;
            }
        }
    }
    Ok(())
}

pub fn decode_row_chunk(
    payload: &[u8],
    schema_hint: Option<&[WireColDesc]>,
) -> Result<(Vec<WireColDesc>, Vec<Vec<WireValue>>), String> {
    let (col_count, row_count, include_schema) =
        parse_chunk_meta(payload).ok_or_else(|| "truncated or invalid chunk header".to_string())?;
    let col_count = col_count as usize;
    let row_count = row_count as usize;
    let mut cursor = 7usize;

    let cols = if include_schema {
        decode_col_descs(payload, &mut cursor, col_count)?
    } else if col_count == 0 {
        Vec::new()
    } else {
        let hint =
            schema_hint.ok_or_else(|| "schema_hint required for schemaless chunk".to_string())?;
        if hint.len() != col_count {
            return Err(format!(
                "schema_hint width {} does not match chunk width {col_count}",
                hint.len()
            ));
        }
        hint.to_vec()
    };

    let bitmap_len = col_count.div_ceil(8);
    let min_bytes = row_count
        .checked_mul(bitmap_len)
        .ok_or_else(|| "row chunk size overflow".to_string())?;
    if payload.len() - cursor < min_bytes {
        return Err("truncated row chunk data".to_string());
    }
    if col_count == 0 && row_count > 0 {
        return Err("non-zero rows with zero columns".to_string());
    }

    let mut rows = Vec::with_capacity(row_count);
    for _ in 0..row_count {
        if cursor + bitmap_len > payload.len() {
            return Err("truncated row null bitmap".to_string());
        }
        let bitmap = &payload[cursor..cursor + bitmap_len];
        cursor += bitmap_len;
        let mut row = Vec::with_capacity(col_count);
        for (c, col) in cols.iter().enumerate() {
            if (bitmap[c >> 3] & (1u8 << (c & 7))) != 0 {
                row.push(WireValue::Null);
            } else {
                row.push(decode_typed_value(col.col_type, payload, &mut cursor)?);
            }
        }
        rows.push(row);
    }

    if cursor != payload.len() {
        return Err(format!(
            "trailing bytes in row chunk: {} unread",
            payload.len() - cursor
        ));
    }
    Ok((cols, rows))
}

pub fn encode_columnar_chunk(
    cols: &[WireColDesc],
    rows: &[Vec<WireValue>],
    include_schema: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let col_count =
        u16::try_from(cols.len()).map_err(|_| "column count exceeds u16::MAX".to_string())?;
    let row_count =
        u32::try_from(rows.len()).map_err(|_| "row count exceeds u32::MAX".to_string())?;

    for row in rows {
        if row.len() != cols.len() {
            return Err(format!(
                "row width {} does not match schema width {}",
                row.len(),
                cols.len()
            ));
        }
    }

    out.extend_from_slice(&col_count.to_le_bytes());
    out.extend_from_slice(&row_count.to_le_bytes());
    out.push(u8::from(include_schema));
    if include_schema {
        encode_col_descs(cols, out)?;
    }

    let bitmap_len = rows.len().div_ceil(8);
    for (c, col) in cols.iter().enumerate() {
        let bm_start = out.len();
        out.resize(bm_start + bitmap_len, 0);
        for (r, row) in rows.iter().enumerate() {
            if matches!(row[c], WireValue::Null) {
                out[bm_start + (r >> 3)] |= 1u8 << (r & 7);
            }
        }

        match col.col_type {
            WireColType::Null => {
                for row in rows {
                    if !matches!(row[c], WireValue::Null) {
                        return Err("non-null value in Null column".to_string());
                    }
                }
            }
            WireColType::Bool => {
                out.reserve(rows.len());
                for row in rows {
                    match row[c] {
                        WireValue::Null => out.push(0),
                        WireValue::Bool(v) => out.push(u8::from(v)),
                        _ => return Err("wire value mismatch for Bool column".to_string()),
                    }
                }
            }
            WireColType::Int64 => {
                out.reserve(rows.len() * 8);
                for row in rows {
                    match row[c] {
                        WireValue::Null => out.extend_from_slice(&0i64.to_le_bytes()),
                        WireValue::Int64(v) => out.extend_from_slice(&v.to_le_bytes()),
                        _ => return Err("wire value mismatch for Int64 column".to_string()),
                    }
                }
            }
            WireColType::Float64 => {
                out.reserve(rows.len() * 8);
                for row in rows {
                    match row[c] {
                        WireValue::Null => out.extend_from_slice(&0u64.to_le_bytes()),
                        WireValue::Float64(v) => out.extend_from_slice(&v.to_bits().to_le_bytes()),
                        _ => return Err("wire value mismatch for Float64 column".to_string()),
                    }
                }
            }
            WireColType::Timestamp => {
                out.reserve(rows.len() * 8);
                for row in rows {
                    match row[c] {
                        WireValue::Null => out.extend_from_slice(&0i64.to_le_bytes()),
                        WireValue::Timestamp(v) => out.extend_from_slice(&v.to_le_bytes()),
                        _ => return Err("wire value mismatch for Timestamp column".to_string()),
                    }
                }
            }
            WireColType::Text => {
                for row in rows {
                    match &row[c] {
                        WireValue::Null => {}
                        WireValue::Text(s) => {
                            let len = u32::try_from(s.len())
                                .map_err(|_| "text value exceeds u32::MAX".to_string())?;
                            out.extend_from_slice(&len.to_le_bytes());
                            out.extend_from_slice(s.as_bytes());
                        }
                        _ => return Err("wire value mismatch for Text column".to_string()),
                    }
                }
            }
            WireColType::Bytes => {
                for row in rows {
                    match &row[c] {
                        WireValue::Null => {}
                        WireValue::Bytes(b) => {
                            let len = u32::try_from(b.len())
                                .map_err(|_| "bytes value exceeds u32::MAX".to_string())?;
                            out.extend_from_slice(&len.to_le_bytes());
                            out.extend_from_slice(b);
                        }
                        _ => return Err("wire value mismatch for Bytes column".to_string()),
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn decode_columnar_chunk(
    payload: &[u8],
    schema_hint: Option<&[WireColDesc]>,
) -> Result<(Vec<WireColDesc>, Vec<Vec<WireValue>>), String> {
    let (col_count, row_count, include_schema) =
        parse_chunk_meta(payload).ok_or_else(|| "truncated or invalid chunk header".to_string())?;
    let col_count = col_count as usize;
    let row_count = row_count as usize;
    let mut cursor = 7usize;

    let cols = if include_schema {
        decode_col_descs(payload, &mut cursor, col_count)?
    } else if col_count == 0 {
        Vec::new()
    } else {
        let hint =
            schema_hint.ok_or_else(|| "schema_hint required for schemaless chunk".to_string())?;
        if hint.len() != col_count {
            return Err(format!(
                "schema_hint width {} does not match chunk width {col_count}",
                hint.len()
            ));
        }
        hint.to_vec()
    };

    let bitmap_len = row_count.div_ceil(8);
    let min_bytes = col_count
        .checked_mul(bitmap_len)
        .ok_or_else(|| "columnar chunk size overflow".to_string())?;
    if payload.len() - cursor < min_bytes {
        return Err("truncated columnar chunk data".to_string());
    }
    if col_count == 0 && row_count > 0 {
        return Err("non-zero rows with zero columns".to_string());
    }

    let mut rows: Vec<Vec<WireValue>> = (0..row_count)
        .map(|_| Vec::with_capacity(col_count))
        .collect();

    for col in &cols {
        if cursor + bitmap_len > payload.len() {
            return Err("truncated columnar null bitmap".to_string());
        }
        let bitmap = &payload[cursor..cursor + bitmap_len];
        cursor += bitmap_len;

        match col.col_type {
            WireColType::Null => {
                for row in &mut rows {
                    row.push(WireValue::Null);
                }
            }
            WireColType::Bool => {
                if cursor + row_count > payload.len() {
                    return Err("truncated columnar bool values".to_string());
                }
                let data = &payload[cursor..cursor + row_count];
                cursor += row_count;
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        match data[r] {
                            0 => row.push(WireValue::Bool(false)),
                            1 => row.push(WireValue::Bool(true)),
                            b => return Err(format!("invalid columnar bool byte: {b}")),
                        }
                    }
                }
            }
            WireColType::Int64 => {
                let byte_len = row_count
                    .checked_mul(8)
                    .ok_or_else(|| "columnar i64 length overflow".to_string())?;
                if cursor + byte_len > payload.len() {
                    return Err("truncated columnar i64 values".to_string());
                }
                let data = &payload[cursor..cursor + byte_len];
                cursor += byte_len;
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        let off = r * 8;
                        let v = i64::from_le_bytes([
                            data[off],
                            data[off + 1],
                            data[off + 2],
                            data[off + 3],
                            data[off + 4],
                            data[off + 5],
                            data[off + 6],
                            data[off + 7],
                        ]);
                        row.push(WireValue::Int64(v));
                    }
                }
            }
            WireColType::Float64 => {
                let byte_len = row_count
                    .checked_mul(8)
                    .ok_or_else(|| "columnar f64 length overflow".to_string())?;
                if cursor + byte_len > payload.len() {
                    return Err("truncated columnar f64 values".to_string());
                }
                let data = &payload[cursor..cursor + byte_len];
                cursor += byte_len;
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        let off = r * 8;
                        let bits = u64::from_le_bytes([
                            data[off],
                            data[off + 1],
                            data[off + 2],
                            data[off + 3],
                            data[off + 4],
                            data[off + 5],
                            data[off + 6],
                            data[off + 7],
                        ]);
                        row.push(WireValue::Float64(f64::from_bits(bits)));
                    }
                }
            }
            WireColType::Timestamp => {
                let byte_len = row_count
                    .checked_mul(8)
                    .ok_or_else(|| "columnar timestamp length overflow".to_string())?;
                if cursor + byte_len > payload.len() {
                    return Err("truncated columnar timestamp values".to_string());
                }
                let data = &payload[cursor..cursor + byte_len];
                cursor += byte_len;
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        let off = r * 8;
                        let v = i64::from_le_bytes([
                            data[off],
                            data[off + 1],
                            data[off + 2],
                            data[off + 3],
                            data[off + 4],
                            data[off + 5],
                            data[off + 6],
                            data[off + 7],
                        ]);
                        row.push(WireValue::Timestamp(v));
                    }
                }
            }
            WireColType::Text => {
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        row.push(decode_typed_value(WireColType::Text, payload, &mut cursor)?);
                    }
                }
            }
            WireColType::Bytes => {
                for (r, row) in rows.iter_mut().enumerate() {
                    if (bitmap[r >> 3] & (1u8 << (r & 7))) != 0 {
                        row.push(WireValue::Null);
                    } else {
                        row.push(decode_typed_value(
                            WireColType::Bytes,
                            payload,
                            &mut cursor,
                        )?);
                    }
                }
            }
        }
    }

    if cursor != payload.len() {
        return Err(format!(
            "trailing bytes in columnar chunk: {} unread",
            payload.len() - cursor
        ));
    }
    Ok((cols, rows))
}

pub fn encode_params(params: &[WireValue], out: &mut Vec<u8>) -> Result<(), String> {
    let count =
        u16::try_from(params.len()).map_err(|_| "param count exceeds u16::MAX".to_string())?;
    out.extend_from_slice(&count.to_le_bytes());
    for param in params {
        match param {
            WireValue::Null => out.push(WireColType::Null as u8),
            WireValue::Bool(v) => {
                out.push(WireColType::Bool as u8);
                out.push(u8::from(*v));
            }
            WireValue::Int64(v) => {
                out.push(WireColType::Int64 as u8);
                out.extend_from_slice(&v.to_le_bytes());
            }
            WireValue::Float64(v) => {
                out.push(WireColType::Float64 as u8);
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            WireValue::Text(s) => {
                let len = u32::try_from(s.len())
                    .map_err(|_| "text param exceeds u32::MAX".to_string())?;
                out.push(WireColType::Text as u8);
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            WireValue::Bytes(b) => {
                let len = u32::try_from(b.len())
                    .map_err(|_| "bytes param exceeds u32::MAX".to_string())?;
                out.push(WireColType::Bytes as u8);
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(b);
            }
            WireValue::Timestamp(v) => {
                out.push(WireColType::Timestamp as u8);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    Ok(())
}

pub fn wire_value_to_json(val: WireValue) -> serde_json::Value {
    match val {
        WireValue::Null => serde_json::Value::Null,
        WireValue::Bool(b) => serde_json::Value::String(if b { "t" } else { "f" }.to_string()),
        WireValue::Int64(v) => serde_json::Value::String(v.to_string()),
        WireValue::Float64(v) => serde_json::Value::String(v.to_string()),
        WireValue::Text(s) => serde_json::Value::String(s),
        WireValue::Timestamp(t) => serde_json::Value::String(t.to_string()),
        WireValue::Bytes(b) => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut s = String::with_capacity(2 + b.len() * 2);
            s.push_str("\\x");
            for byte in b {
                s.push(HEX[(byte >> 4) as usize] as char);
                s.push(HEX[(byte & 0x0f) as usize] as char);
            }
            serde_json::Value::String(s)
        }
    }
}

pub fn extract_scram_text(payload: &[u8]) -> Result<&str, String> {
    if payload.len() >= 9 && payload[0] == b'R' {
        let code = u32::from_be_bytes([payload[5], payload[6], payload[7], payload[8]]);
        if code == 11 || code == 12 {
            let msg_len =
                i32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
            let end = (1 + msg_len).min(payload.len());
            if end >= 9 {
                return std::str::from_utf8(&payload[9..end])
                    .map_err(|_| "invalid UTF-8 SCRAM payload".to_string());
            }
        }
    }
    std::str::from_utf8(payload).map_err(|_| "invalid UTF-8 SCRAM payload".to_string())
}

pub(crate) struct ScramClientState<'a> {
    password: &'a str,
    client_nonce: String,
    client_first_bare: String,
    expected_server_sig: Option<[u8; 32]>,
}

impl<'a> ScramClientState<'a> {
    pub(crate) fn start(password: &'a str) -> Result<(Self, String), String> {
        let mut nonce_bytes = [0u8; 18];
        SystemRandom::new()
            .fill(&mut nonce_bytes)
            .map_err(|_| "SCRAM nonce CSPRNG failure".to_string())?;
        let client_nonce = B64.encode(nonce_bytes);
        let client_first_bare = format!("n=,r={client_nonce}");
        let client_first = format!("n,,{client_first_bare}");
        Ok((
            Self {
                password,
                client_nonce,
                client_first_bare,
                expected_server_sig: None,
            },
            client_first,
        ))
    }

    pub(crate) fn handle_server_first(&mut self, server_first: &str) -> Result<String, String> {
        let mut nonce = None;
        let mut salt_b64 = None;
        let mut iter = None;
        for part in server_first.split(',') {
            if let Some(v) = part.strip_prefix("r=") {
                nonce = Some(v);
            } else if let Some(v) = part.strip_prefix("s=") {
                salt_b64 = Some(v);
            } else if let Some(v) = part.strip_prefix("i=") {
                iter = v.parse::<u32>().ok();
            }
        }
        let full_nonce = nonce.ok_or_else(|| "SCRAM server-first missing nonce".to_string())?;
        if !full_nonce.starts_with(&self.client_nonce) {
            return Err("SCRAM server nonce mismatch".to_string());
        }
        let salt = B64
            .decode(salt_b64.unwrap_or_default())
            .map_err(|_| "invalid SCRAM salt".to_string())?;
        let iterations = NonZeroU32::new(iter.unwrap_or(0))
            .ok_or_else(|| "invalid SCRAM iteration count".to_string())?;

        let mut salted_password = [0u8; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iterations,
            &salt,
            self.password.as_bytes(),
            &mut salted_password,
        );

        let sp_key = hmac::Key::new(hmac::HMAC_SHA256, &salted_password);
        let client_key = hmac::sign(&sp_key, b"Client Key");
        let server_key = hmac::sign(&sp_key, b"Server Key");

        let stored_key = digest(&SHA256, client_key.as_ref());
        let client_final_without_proof = format!("c=biws,r={full_nonce}");
        let auth_message = format!(
            "{},{},{}",
            self.client_first_bare, server_first, client_final_without_proof
        );

        let sk_hmac = hmac::Key::new(hmac::HMAC_SHA256, stored_key.as_ref());
        let client_sig = hmac::sign(&sk_hmac, auth_message.as_bytes());
        let mut proof = [0u8; 32];
        for (dst, (a, b)) in proof
            .iter_mut()
            .zip(client_key.as_ref().iter().zip(client_sig.as_ref().iter()))
        {
            *dst = a ^ b;
        }

        let srv_hmac = hmac::Key::new(hmac::HMAC_SHA256, server_key.as_ref());
        let expected_srv = hmac::sign(&srv_hmac, auth_message.as_bytes());
        let mut sig = [0u8; 32];
        sig.copy_from_slice(expected_srv.as_ref());
        self.expected_server_sig = Some(sig);

        Ok(format!(
            "{client_final_without_proof},p={}",
            B64.encode(proof)
        ))
    }

    pub(crate) fn verify_server_final(self, server_final: &str) -> Result<(), String> {
        let Some(expected) = self.expected_server_sig else {
            return Err("invalid SCRAM state on server-final".to_string());
        };
        let sig_b64 = server_final
            .strip_prefix("v=")
            .ok_or_else(|| format!("SCRAM server-final error: {server_final}"))?;
        let actual = B64
            .decode(sig_b64)
            .map_err(|_| "invalid SCRAM server signature".to_string())?;
        if actual.as_slice() != expected.as_slice() {
            return Err("SCRAM server signature verification failed".to_string());
        }
        Ok(())
    }
}
