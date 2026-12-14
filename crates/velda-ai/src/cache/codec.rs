use std::sync::Arc;

use super::CACHE_MAX_SSE_CAPTURE_BYTES;
use super::query::skip_ws;
use super::simd::{QuantizedVec, normalize_unit_vec, quantize_unit_vec};

const RECORD_MAGIC: [u8; 4] = *b"VSC2";

#[derive(Clone)]
pub struct SemanticRecord {
    pub exact_hash: u128,
    pub expires_at_sec: u64,
    pub total_tokens: u64,
    pub scale: f32,
    pub qvec: Box<[i8]>,
    pub payload: Arc<[u8]>,
}

pub fn encode_semantic_record(rec: &SemanticRecord, out: &mut Vec<u8>) {
    out.clear();
    let total_len = 48 + rec.qvec.len() + rec.payload.len();
    out.reserve(total_len);
    out.extend_from_slice(&RECORD_MAGIC);
    out.extend_from_slice(&rec.exact_hash.to_le_bytes());
    out.extend_from_slice(&rec.expires_at_sec.to_le_bytes());
    out.extend_from_slice(&rec.total_tokens.to_le_bytes());
    out.extend_from_slice(&rec.scale.to_le_bytes());
    out.extend_from_slice(&(rec.qvec.len() as u32).to_le_bytes());
    out.extend_from_slice(&(rec.payload.len() as u32).to_le_bytes());
    for &q in rec.qvec.iter() {
        out.push(q as u8);
    }
    out.extend_from_slice(&rec.payload);
}

pub fn decode_semantic_record(bytes: &[u8]) -> Option<SemanticRecord> {
    if bytes.len() < 48 || bytes[..4] != RECORD_MAGIC {
        return None;
    }
    let exact_hash = u128::from_le_bytes(bytes[4..20].try_into().ok()?);
    let expires_at_sec = u64::from_le_bytes(bytes[20..28].try_into().ok()?);
    let total_tokens = u64::from_le_bytes(bytes[28..36].try_into().ok()?);
    let scale = f32::from_le_bytes(bytes[36..40].try_into().ok()?);
    let dim = u32::from_le_bytes(bytes[40..44].try_into().ok()?) as usize;
    let payload_len = u32::from_le_bytes(bytes[44..48].try_into().ok()?) as usize;
    if !scale.is_finite()
        || scale <= 0.0
        || dim == 0
        || dim > 8192
        || payload_len > CACHE_MAX_SSE_CAPTURE_BYTES
    {
        return None;
    }
    let payload_start = 48usize.checked_add(dim)?;
    let expected = payload_start.checked_add(payload_len)?;
    if bytes.len() != expected {
        return None;
    }
    let mut qvec = Vec::with_capacity(dim);
    for &b in &bytes[48..payload_start] {
        qvec.push(b as i8);
    }
    let payload: Arc<[u8]> = Arc::from(&bytes[payload_start..expected]);
    Some(SemanticRecord {
        exact_hash,
        expires_at_sec,
        total_tokens,
        scale,
        qvec: qvec.into_boxed_slice(),
        payload,
    })
}

pub fn parse_embedding_vector(body: &[u8]) -> Option<QuantizedVec> {
    const NEEDLE: &[u8] = b"\"embedding\"";
    let mut pos = 0usize;
    let arr_start = loop {
        let rel = body[pos..]
            .windows(NEEDLE.len())
            .position(|w| w == NEEDLE)?;
        let after_key = skip_ws(body, pos + rel + NEEDLE.len());
        if after_key < body.len() && body[after_key] == b':' {
            let val = skip_ws(body, after_key + 1);
            if val < body.len() && body[val] == b'[' {
                break val + 1;
            }
        }
        pos = pos + rel + NEEDLE.len();
    };

    let mut i = arr_start;
    let mut vec = Vec::with_capacity(384);
    while i < body.len() {
        i = skip_ws(body, i);
        if i >= body.len() {
            return None;
        }
        if body[i] == b']' {
            break;
        }
        let num_start = i;
        while i < body.len() && !matches!(body[i], b',' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        let s = std::str::from_utf8(&body[num_start..i]).ok()?;
        let val: f32 = s.parse().ok()?;
        if !val.is_finite() {
            return None;
        }
        vec.push(val);
        if vec.len() > 8192 {
            return None;
        }
        i = skip_ws(body, i);
        if i < body.len() && body[i] == b',' {
            i += 1;
        }
    }

    if vec.is_empty() || !normalize_unit_vec(&mut vec) {
        return None;
    }
    quantize_unit_vec(&vec)
}

/// Builds an OpenAI `/v1/embeddings` JSON body safely escaping `query_text`.
pub fn build_embedding_request_json(model: &str, query_text: &str, out: &mut Vec<u8>) {
    out.clear();
    out.reserve(32 + model.len() + query_text.len());
    out.extend_from_slice(b"{\"model\":\"");
    push_json_escaped(model.as_bytes(), out);
    out.extend_from_slice(b"\",\"input\":\"");
    push_json_escaped(query_text.as_bytes(), out);
    out.extend_from_slice(b"\"}");
}

fn push_json_escaped(src: &[u8], out: &mut Vec<u8>) {
    for &b in src {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x00..=0x1f => {
                out.extend_from_slice(b"\\u00");
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.push(HEX[(b >> 4) as usize]);
                out.push(HEX[(b & 0xf) as usize]);
            }
            _ => out.push(b),
        }
    }
}
