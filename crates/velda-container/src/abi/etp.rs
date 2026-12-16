use crate::error::ContainerError;

pub const MAX_ETP_BINDINGS: usize = 64;
pub const MAX_ETP_REQUEST_BYTES: usize = 1024 * 1024;
pub const MAX_ETP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

pub const ETP_ERR_INVALID_BINDING: i32 = -1;
pub const ETP_ERR_DISABLED: i32 = -2;
pub const ETP_ERR_INVALID_MEMORY: i32 = -3;
pub const ETP_ERR_MALFORMED_REQUEST: i32 = -4;
pub const ETP_ERR_OUTPUT_TOO_SMALL: i32 = -5;
pub const ETP_ERR_BUDGET_EXCEEDED: i32 = -6;
pub const ETP_ERR_INTERNAL: i32 = -7;

pub const ETP_VERB_GET: u16 = 1;
pub const ETP_VERB_SET: u16 = 2;
pub const ETP_VERB_DEL: u16 = 3;
pub const ETP_VERB_INCR: u16 = 4;
pub const ETP_VERB_EXPIRE: u16 = 5;
pub const ETP_VERB_HGET: u16 = 6;
pub const ETP_VERB_HSET: u16 = 7;

pub const ETP_VERB_QUERY: u16 = 10;
pub const ETP_VERB_EXEC: u16 = 11;
pub const ETP_VERB_TX_BEGIN: u16 = 12;
pub const ETP_VERB_TX_COMMIT: u16 = 13;
pub const ETP_VERB_TX_ROLLBACK: u16 = 14;

pub const ETP_VERB_PUT_OBJECT: u16 = 20;
pub const ETP_VERB_GET_OBJECT: u16 = 21;
pub const ETP_VERB_DEL_OBJECT: u16 = 22;
pub const ETP_VERB_HEAD_OBJECT: u16 = 23;

pub const ETP_VERB_PRODUCE: u16 = 30;
pub const ETP_VERB_PUBLISH: u16 = 31;
pub const ETP_VERB_REQUEST: u16 = 32;

pub const ETP_VERB_INVOKE: u16 = 40;
pub const ETP_VERB_HTTP_GET: u16 = 41;
pub const ETP_VERB_HTTP_POST: u16 = 42;
pub const ETP_VERB_HTTP_PUT: u16 = 43;
pub const ETP_VERB_HTTP_DELETE: u16 = 44;
pub const ETP_VERB_HTTP_PATCH: u16 = 45;

pub const ETP_VERB_RAW: u16 = 255;

pub const ETP_STATUS_OK: u16 = 0;
pub const ETP_STATUS_NOT_FOUND: u16 = 1;
pub const ETP_STATUS_INVALID_REQUEST: u16 = 2;
pub const ETP_STATUS_PERMISSION_DENIED: u16 = 3;
pub const ETP_STATUS_TIMEOUT: u16 = 4;
pub const ETP_STATUS_BACKEND_ERROR: u16 = 5;
pub const ETP_STATUS_UNAVAILABLE: u16 = 6;

const REQ_HEADER_LEN: usize = 16;
const RESP_HEADER_LEN: usize = 12;
const MAX_META_ENTRIES: usize = 256;
const ETP_ENTRY_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEtpCall {
    pub binding_idx: u16,
    pub request: Vec<u8>,
    pub out_ptr: u32,
    pub out_cap: u32,
}

/// Contiguous read-only table baked into container memory:
/// `[count: u32] [entries: count * 16B (id_off:u32, id_len:u16, kind_len:u16, kind_off:u32, binding_idx:u16, reserved:u16)] [utf8 string pool]`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakedEtpTable {
    bytes: Vec<u8>,
    count: u16,
}

impl BakedEtpTable {
    #[inline]
    pub fn empty() -> Self {
        Self {
            bytes: Vec::new(),
            count: 0,
        }
    }

    pub fn build(entries: &[(&str, &str)]) -> Result<Self, ContainerError> {
        if entries.is_empty() {
            return Ok(Self::empty());
        }
        if entries.len() > MAX_ETP_BINDINGS {
            return Err(ContainerError::Config(format!(
                "container declares {} ETP bindings, exceeding limit {}",
                entries.len(),
                MAX_ETP_BINDINGS
            )));
        }

        let mut pool_bytes = 0usize;
        for (i, &(id, kind)) in entries.iter().enumerate() {
            if id.is_empty() || id.len() > u16::MAX as usize {
                return Err(ContainerError::Config(format!("invalid etp_id '{id}'")));
            }
            if kind.is_empty() || kind.len() > u16::MAX as usize {
                return Err(ContainerError::Config(format!(
                    "etp '{id}' has invalid kind '{kind}'"
                )));
            }
            if entries[..i].iter().any(|&(prev, _)| prev == id) {
                return Err(ContainerError::Config(format!(
                    "duplicate etp_id '{id}' in container bindings"
                )));
            }
            pool_bytes = pool_bytes
                .checked_add(id.len())
                .and_then(|n| n.checked_add(kind.len()))
                .ok_or_else(|| ContainerError::Config("etp table size overflow".into()))?;
        }

        let header_bytes = 4 + entries.len() * ETP_ENTRY_LEN;
        let mut bytes = vec![0u8; header_bytes + pool_bytes];
        bytes[0..4].copy_from_slice(&(entries.len() as u32).to_le_bytes());

        let mut cursor = header_bytes;
        for (idx, &(id, kind)) in entries.iter().enumerate() {
            let ib = id.as_bytes();
            let kb = kind.as_bytes();
            let id_off = cursor as u32;
            bytes[cursor..cursor + ib.len()].copy_from_slice(ib);
            cursor += ib.len();
            let kind_off = cursor as u32;
            bytes[cursor..cursor + kb.len()].copy_from_slice(kb);
            cursor += kb.len();

            let off = 4 + idx * ETP_ENTRY_LEN;
            bytes[off..off + 4].copy_from_slice(&id_off.to_le_bytes());
            bytes[off + 4..off + 6].copy_from_slice(&(ib.len() as u16).to_le_bytes());
            bytes[off + 6..off + 8].copy_from_slice(&(kb.len() as u16).to_le_bytes());
            bytes[off + 8..off + 12].copy_from_slice(&kind_off.to_le_bytes());
            bytes[off + 12..off + 14].copy_from_slice(&(idx as u16).to_le_bytes());
            bytes[off + 14..off + 16].copy_from_slice(&0u16.to_le_bytes());
        }

        Ok(Self {
            bytes,
            count: entries.len() as u16,
        })
    }

    #[inline(always)]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[inline(always)]
    pub fn count(&self) -> u16 {
        self.count
    }

    pub fn lookup(&self, etp_id: &str) -> Option<(u16, &str)> {
        if self.bytes.len() < 4 {
            return None;
        }
        let count = u32::from_le_bytes([self.bytes[0], self.bytes[1], self.bytes[2], self.bytes[3]])
            as usize;
        let target = etp_id.as_bytes();
        for idx in 0..count {
            let off = 4 + idx * ETP_ENTRY_LEN;
            if off + ETP_ENTRY_LEN > self.bytes.len() {
                return None;
            }
            let id_off = u32::from_le_bytes([
                self.bytes[off],
                self.bytes[off + 1],
                self.bytes[off + 2],
                self.bytes[off + 3],
            ]) as usize;
            let id_len = u16::from_le_bytes([self.bytes[off + 4], self.bytes[off + 5]]) as usize;
            let kind_len = u16::from_le_bytes([self.bytes[off + 6], self.bytes[off + 7]]) as usize;
            let kind_off = u32::from_le_bytes([
                self.bytes[off + 8],
                self.bytes[off + 9],
                self.bytes[off + 10],
                self.bytes[off + 11],
            ]) as usize;
            let binding_idx = u16::from_le_bytes([self.bytes[off + 12], self.bytes[off + 13]]);
            if id_len == target.len() && self.bytes.get(id_off..id_off + id_len) == Some(target) {
                let kind = self
                    .bytes
                    .get(kind_off..kind_off + kind_len)
                    .and_then(|s| std::str::from_utf8(s).ok())?;
                return Some((binding_idx, kind));
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtpRequestView<'a> {
    pub verb: u16,
    pub flags: u16,
    pub target: &'a [u8],
    pub meta: Vec<(&'a [u8], &'a [u8])>,
    pub body: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtpResponseView<'a> {
    pub status: u16,
    pub flags: u16,
    pub meta: Vec<(&'a [u8], &'a [u8])>,
    pub body: &'a [u8],
}

pub fn encode_etp_request(
    verb: u16,
    flags: u16,
    target: &[u8],
    meta: &[(&[u8], &[u8])],
    body: &[u8],
) -> Vec<u8> {
    let meta_bytes: usize = meta.iter().map(|(k, v)| 6 + k.len() + v.len()).sum();
    let mut out = Vec::with_capacity(REQ_HEADER_LEN + target.len() + meta_bytes + body.len());
    out.extend_from_slice(&verb.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(target.len() as u32).to_le_bytes());
    out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(target);
    for &(k, v) in meta {
        out.extend_from_slice(&(k.len() as u16).to_le_bytes());
        out.extend_from_slice(&(v.len() as u32).to_le_bytes());
        out.extend_from_slice(k);
        out.extend_from_slice(v);
    }
    out.extend_from_slice(body);
    out
}

pub fn decode_etp_request(buf: &[u8]) -> Result<EtpRequestView<'_>, &'static str> {
    if buf.len() < REQ_HEADER_LEN {
        return Err("etp request envelope truncated");
    }
    let verb = u16::from_le_bytes([buf[0], buf[1]]);
    let flags = u16::from_le_bytes([buf[2], buf[3]]);
    let target_len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let meta_count = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]) as usize;
    let body_len = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]) as usize;
    if meta_count > MAX_META_ENTRIES {
        return Err("etp request meta count exceeds limit");
    }
    let mut cur = REQ_HEADER_LEN;
    let target_end = cur
        .checked_add(target_len)
        .ok_or("target length overflow")?;
    let target = buf.get(cur..target_end).ok_or("target out of bounds")?;
    cur = target_end;

    let mut meta = Vec::with_capacity(meta_count);
    for _ in 0..meta_count {
        if cur + 6 > buf.len() {
            return Err("meta entry header truncated");
        }
        let klen = u16::from_le_bytes([buf[cur], buf[cur + 1]]) as usize;
        let vlen =
            u32::from_le_bytes([buf[cur + 2], buf[cur + 3], buf[cur + 4], buf[cur + 5]]) as usize;
        cur += 6;
        let kend = cur.checked_add(klen).ok_or("meta key length overflow")?;
        let vend = kend.checked_add(vlen).ok_or("meta val length overflow")?;
        if vend > buf.len() {
            return Err("meta entry payload truncated");
        }
        meta.push((&buf[cur..kend], &buf[kend..vend]));
        cur = vend;
    }

    let body_end = cur.checked_add(body_len).ok_or("body length overflow")?;
    let body = buf.get(cur..body_end).ok_or("body out of bounds")?;
    if body_end != buf.len() {
        return Err("trailing bytes in etp request envelope");
    }

    Ok(EtpRequestView {
        verb,
        flags,
        target,
        meta,
        body,
    })
}

pub fn encode_etp_response(
    status: u16,
    flags: u16,
    meta: &[(&[u8], &[u8])],
    body: &[u8],
) -> Vec<u8> {
    let meta_bytes: usize = meta.iter().map(|(k, v)| 6 + k.len() + v.len()).sum();
    let mut out = Vec::with_capacity(RESP_HEADER_LEN + meta_bytes + body.len());
    encode_etp_response_into(status, flags, meta, body, &mut out);
    out
}

pub fn encode_etp_response_into<K: AsRef<[u8]>, V: AsRef<[u8]>>(
    status: u16,
    flags: u16,
    meta: &[(K, V)],
    body: &[u8],
    out: &mut Vec<u8>,
) {
    let meta_bytes: usize = meta
        .iter()
        .map(|(k, v)| 6 + k.as_ref().len() + v.as_ref().len())
        .sum();
    out.reserve(RESP_HEADER_LEN + meta_bytes + body.len());
    out.extend_from_slice(&status.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    for (k, v) in meta {
        let kb = k.as_ref();
        let vb = v.as_ref();
        out.extend_from_slice(&(kb.len() as u16).to_le_bytes());
        out.extend_from_slice(&(vb.len() as u32).to_le_bytes());
        out.extend_from_slice(kb);
        out.extend_from_slice(vb);
    }
    out.extend_from_slice(body);
}

pub fn decode_etp_response(buf: &[u8]) -> Result<EtpResponseView<'_>, &'static str> {
    if buf.len() < RESP_HEADER_LEN {
        return Err("etp response envelope truncated");
    }
    let status = u16::from_le_bytes([buf[0], buf[1]]);
    let flags = u16::from_le_bytes([buf[2], buf[3]]);
    let meta_count = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let body_len = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]) as usize;
    if meta_count > MAX_META_ENTRIES {
        return Err("etp response meta count exceeds limit");
    }
    let mut cur = RESP_HEADER_LEN;
    let mut meta = Vec::with_capacity(meta_count);
    for _ in 0..meta_count {
        if cur + 6 > buf.len() {
            return Err("meta entry header truncated");
        }
        let klen = u16::from_le_bytes([buf[cur], buf[cur + 1]]) as usize;
        let vlen =
            u32::from_le_bytes([buf[cur + 2], buf[cur + 3], buf[cur + 4], buf[cur + 5]]) as usize;
        cur += 6;
        let kend = cur.checked_add(klen).ok_or("meta key length overflow")?;
        let vend = kend.checked_add(vlen).ok_or("meta val length overflow")?;
        if vend > buf.len() {
            return Err("meta entry payload truncated");
        }
        meta.push((&buf[cur..kend], &buf[kend..vend]));
        cur = vend;
    }

    let body_end = cur.checked_add(body_len).ok_or("body length overflow")?;
    let body = buf.get(cur..body_end).ok_or("body out of bounds")?;
    if body_end != buf.len() {
        return Err("trailing bytes in etp response envelope");
    }

    Ok(EtpResponseView {
        status,
        flags,
        meta,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baked_etp_table_lookup() {
        let tbl =
            BakedEtpTable::build(&[("pg-orders", "postgres"), ("redis-edge", "redis")]).unwrap();
        assert_eq!(tbl.count(), 2);
        assert_eq!(tbl.lookup("pg-orders"), Some((0, "postgres")));
        assert_eq!(tbl.lookup("redis-edge"), Some((1, "redis")));
        assert_eq!(tbl.lookup("unknown"), None);
        assert!(BakedEtpTable::build(&[("dup", "redis"), ("dup", "valkey")]).is_err());
    }

    #[test]
    fn envelope_roundtrip() {
        let req_bytes =
            encode_etp_request(ETP_VERB_SET, 0, b"sess:1", &[(b"ttl", b"60")], b"payload");
        let req = decode_etp_request(&req_bytes).unwrap();
        assert_eq!(req.verb, ETP_VERB_SET);
        assert_eq!(req.target, b"sess:1");
        assert_eq!(req.meta, vec![(&b"ttl"[..], &b"60"[..])]);
        assert_eq!(req.body, b"payload");

        let resp_bytes =
            encode_etp_response(ETP_STATUS_OK, 0, &[(b"etag", b"v1")], b"{\"ok\":true}");
        let resp = decode_etp_response(&resp_bytes).unwrap();
        assert_eq!(resp.status, ETP_STATUS_OK);
        assert_eq!(resp.meta, vec![(&b"etag"[..], &b"v1"[..])]);
        assert_eq!(resp.body, b"{\"ok\":true}");
    }
}
