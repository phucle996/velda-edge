use std::num::NonZeroU64;

use sha2::{Digest, Sha256};

use crate::error::OpenAiErrorKind;

const EMPTY_SLOT: u32 = u32::MAX;
const MAX_BOUNDED_LIMIT: u64 = (i64::MAX / 4) as u64;

pub const AI_TOKEN_PREFIX: &[u8; 4] = b"vda_";
pub const AI_TOKEN_LEN: usize = 52;
pub const TTL_NEVER: u32 = u32::MAX;
pub const ACL_DENY_ALL: u8 = 0;
pub const ACL_ALLOW_ALL: u8 = u8::MAX;
pub const MAX_AI_MODELS: usize = 256;
pub const MAX_ACL_SETS: usize = 254;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenLimit(Option<NonZeroU64>);

impl TokenLimit {
    #[inline(always)]
    pub const fn from_raw(limit: u64) -> Self {
        let clamped = if limit > MAX_BOUNDED_LIMIT {
            MAX_BOUNDED_LIMIT
        } else {
            limit
        };
        Self(NonZeroU64::new(clamped))
    }

    #[inline(always)]
    pub const fn is_unlimited(self) -> bool {
        self.0.is_none()
    }

    #[inline(always)]
    pub const fn limit_i64(self) -> Option<i64> {
        match self.0 {
            Some(n) => Some(n.get() as i64),
            None => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiKeySpec {
    pub key_hash: [u8; 32],
    pub ttl_secs: u32,
    pub allowed_models: Vec<String>,
    pub tokens_5h_limit: u64,
    pub tokens_7d_limit: u64,
    pub max_inflight: u32,
}

#[derive(Debug, Clone, Copy)]
#[repr(C, align(64))]
pub struct AiKeyEntry {
    pub key_hash: [u8; 32],
    pub tokens_5h_limit: u64,
    pub tokens_7d_limit: u64,
    pub ttl_secs: u32,
    pub max_inflight: u32,
    pub model_scope: u8,
    _pad: [u8; 7],
}

#[derive(Debug)]
#[repr(C, align(64))]
pub struct AiKeyTable {
    slots: Box<[u32]>,
    pub entries: Box<[AiKeyEntry]>,
    acl_sets: Box<[[u64; 4]]>,
    mask: usize,
    pub base_sec: u64,
}

const _: () = {
    assert!(std::mem::align_of::<AiKeyEntry>() == 64);
    assert!(std::mem::size_of::<AiKeyEntry>() == 64);
    assert!(std::mem::offset_of!(AiKeyEntry, key_hash) == 0);
    assert!(std::mem::offset_of!(AiKeyEntry, tokens_5h_limit) == 32);
    assert!(std::mem::offset_of!(AiKeyEntry, tokens_7d_limit) == 40);
    assert!(std::mem::offset_of!(AiKeyEntry, ttl_secs) == 48);
    assert!(std::mem::offset_of!(AiKeyEntry, max_inflight) == 52);
    assert!(std::mem::offset_of!(AiKeyEntry, model_scope) == 56);
    assert!(std::mem::align_of::<AiKeyTable>() == 64);
    assert!(std::mem::size_of::<AiKeyTable>() == 64);
    assert!(std::mem::offset_of!(AiKeyTable, base_sec) == 56);
};

#[inline(always)]
fn load_u64_at(s: &[u8; 32], off: usize) -> u64 {
    u64::from_ne_bytes([
        s[off],
        s[off + 1],
        s[off + 2],
        s[off + 3],
        s[off + 4],
        s[off + 5],
        s[off + 6],
        s[off + 7],
    ])
}

#[inline(always)]
fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let d0 = load_u64_at(a, 0) ^ load_u64_at(b, 0);
    let d1 = load_u64_at(a, 8) ^ load_u64_at(b, 8);
    let d2 = load_u64_at(a, 16) ^ load_u64_at(b, 16);
    let d3 = load_u64_at(a, 24) ^ load_u64_at(b, 24);
    (d0 | d1 | d2 | d3) == 0
}

#[inline(always)]
pub fn is_valid_token_shape(token: &[u8]) -> bool {
    token.len() == AI_TOKEN_LEN
        && u32::from_ne_bytes([token[0], token[1], token[2], token[3]])
            == u32::from_ne_bytes(*AI_TOKEN_PREFIX)
}

#[inline]
pub fn sha256_token(token: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(token);
    let out = h.finalize();
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&out);
    buf
}

#[inline]
pub fn format_key_hash_id<'a>(hash: &[u8; 32], out: &'a mut [u8; 32]) -> &'a str {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut i = 0usize;
    while i < 16 {
        let b = hash[i];
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0x0f) as usize];
        i += 1;
    }
    // SAFETY: `out` contains only lowercase ASCII hex bytes from `HEX`.
    unsafe { std::str::from_utf8_unchecked(out) }
}

#[inline]
pub fn extract_bearer(auth_header: &[u8]) -> Option<&[u8]> {
    if auth_header.len() <= 7 {
        return None;
    }
    if !auth_header[..7].eq_ignore_ascii_case(b"bearer ") {
        return None;
    }
    let mut s = &auth_header[7..];
    while let Some(&first) = s.first() {
        if first == b' ' || first == b'\t' {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last == b' ' || last == b'\t' || last == b'\r' || last == b'\n' {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    if s.is_empty() { None } else { Some(s) }
}

fn resolve_model_scope(
    allowed_models: &[String],
    model_ids: &[&str],
    acl_sets: &mut Vec<[u64; 4]>,
) -> u8 {
    if allowed_models.is_empty() {
        return ACL_DENY_ALL;
    }
    if allowed_models.iter().any(|m| m.trim() == "*") {
        return ACL_ALLOW_ALL;
    }
    let mut bits = [0u64; 4];
    for raw in allowed_models {
        let name = raw.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(pos) = model_ids.iter().position(|&id| id == name)
            && pos < MAX_AI_MODELS
        {
            bits[pos >> 6] |= 1u64 << (pos & 63);
        }
    }
    if bits == [0u64; 4] {
        return ACL_DENY_ALL;
    }
    if let Some(existing) = acl_sets.iter().position(|&b| b == bits) {
        return (existing + 1) as u8;
    }
    if acl_sets.len() >= MAX_ACL_SETS {
        return ACL_DENY_ALL;
    }
    acl_sets.push(bits);
    acl_sets.len() as u8
}

impl AiKeyTable {
    pub fn build(specs: &[AiKeySpec], model_ids: &[&str], base_sec: u64) -> Self {
        let count = specs.len();
        if count == 0 {
            return Self {
                entries: Box::new([]),
                slots: Box::new([EMPTY_SLOT]),
                acl_sets: Box::new([]),
                mask: 0,
                base_sec,
            };
        }
        let cap = (count * 2).next_power_of_two().max(8);
        let mask = cap - 1;
        let mut slots = vec![EMPTY_SLOT; cap];
        let mut entries = Vec::with_capacity(count);
        let mut acl_sets: Vec<[u64; 4]> = Vec::new();

        for (idx, spec) in specs.iter().enumerate() {
            let model_scope = resolve_model_scope(&spec.allowed_models, model_ids, &mut acl_sets);

            entries.push(AiKeyEntry {
                key_hash: spec.key_hash,
                tokens_5h_limit: spec.tokens_5h_limit,
                tokens_7d_limit: spec.tokens_7d_limit,
                ttl_secs: spec.ttl_secs,
                max_inflight: spec.max_inflight,
                model_scope,
                _pad: [0u8; 7],
            });

            let h0 = u64::from_le_bytes([
                spec.key_hash[0],
                spec.key_hash[1],
                spec.key_hash[2],
                spec.key_hash[3],
                spec.key_hash[4],
                spec.key_hash[5],
                spec.key_hash[6],
                spec.key_hash[7],
            ]);
            let mut pos = (h0 as usize) & mask;
            while slots[pos] != EMPTY_SLOT {
                pos = (pos + 1) & mask;
            }
            slots[pos] = idx as u32;
        }

        Self {
            entries: entries.into_boxed_slice(),
            slots: slots.into_boxed_slice(),
            acl_sets: acl_sets.into_boxed_slice(),
            mask,
            base_sec,
        }
    }

    pub fn authenticate_hash(
        &self,
        key_hash: &[u8; 32],
        now_sec: u64,
    ) -> Result<u32, OpenAiErrorKind> {
        if self.entries.is_empty() {
            return Err(OpenAiErrorKind::Unauthorized);
        }
        let h0 = u64::from_le_bytes([
            key_hash[0],
            key_hash[1],
            key_hash[2],
            key_hash[3],
            key_hash[4],
            key_hash[5],
            key_hash[6],
            key_hash[7],
        ]);
        let mut pos = (h0 as usize) & self.mask;
        let mut probes = 0usize;
        while probes <= self.mask {
            let slot = self.slots[pos];
            if slot == EMPTY_SLOT {
                return Err(OpenAiErrorKind::Unauthorized);
            }
            let entry = &self.entries[slot as usize];
            if ct_eq_32(&entry.key_hash, key_hash) {
                if entry.ttl_secs != TTL_NEVER
                    && now_sec.saturating_sub(self.base_sec) >= (entry.ttl_secs as u64)
                {
                    return Err(OpenAiErrorKind::KeyExpired);
                }
                return Ok(slot);
            }
            pos = (pos + 1) & self.mask;
            probes += 1;
        }
        Err(OpenAiErrorKind::Unauthorized)
    }

    #[inline]
    pub fn authenticate(&self, bearer_token: &[u8], now_sec: u64) -> Result<u32, OpenAiErrorKind> {
        if !is_valid_token_shape(bearer_token) {
            return Err(OpenAiErrorKind::Unauthorized);
        }
        let digest = sha256_token(bearer_token);
        self.authenticate_hash(&digest, now_sec)
    }

    #[inline(always)]
    pub fn is_model_id_allowed(&self, key_idx: u32, model_id: u8) -> bool {
        let Some(entry) = self.entries.get(key_idx as usize) else {
            return false;
        };
        match entry.model_scope {
            ACL_DENY_ALL => false,
            ACL_ALLOW_ALL => true,
            acl_id => {
                let Some(bits) = self.acl_sets.get((acl_id - 1) as usize) else {
                    return false;
                };
                let word = (model_id >> 6) as usize;
                let bit = model_id & 63;
                ((bits[word] >> bit) & 1) != 0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::OpenAiErrorKind;

    #[test]
    fn auth_allowlist_fail_closed() {
        let raw_a = b"vda_00000000000000000000000000000000000000000000000a";
        let raw_b = b"vda_00000000000000000000000000000000000000000000000b";
        let raw_c = b"vda_00000000000000000000000000000000000000000000000c";
        let raw_d = b"vda_00000000000000000000000000000000000000000000000d";
        let models = ["llama-70b", "qwen-72b"];
        let base_sec = 1_000u64;
        let table = AiKeyTable::build(
            &[
                AiKeySpec {
                    key_hash: sha256_token(raw_a),
                    ttl_secs: TTL_NEVER,
                    allowed_models: vec![],
                    tokens_5h_limit: 0,
                    tokens_7d_limit: 1000,
                    max_inflight: 2,
                },
                AiKeySpec {
                    key_hash: sha256_token(raw_b),
                    ttl_secs: 4_000,
                    allowed_models: vec!["*".into()],
                    tokens_5h_limit: 100_000,
                    tokens_7d_limit: 0,
                    max_inflight: 0,
                },
                AiKeySpec {
                    key_hash: sha256_token(raw_c),
                    ttl_secs: TTL_NEVER,
                    allowed_models: vec!["qwen-72b".into()],
                    tokens_5h_limit: 50_000,
                    tokens_7d_limit: 0,
                    max_inflight: 4,
                },
                AiKeySpec {
                    key_hash: sha256_token(raw_d),
                    ttl_secs: 0,
                    allowed_models: vec!["*".into()],
                    tokens_5h_limit: 0,
                    tokens_7d_limit: 0,
                    max_inflight: 0,
                },
            ],
            &models,
            base_sec,
        );

        assert_eq!(
            extract_bearer(b"Bearer vda_00000000000000000000000000000000000000000000000a"),
            Some(&raw_a[..])
        );
        assert_eq!(
            table.authenticate(b"bad_short_token", base_sec),
            Err(OpenAiErrorKind::Unauthorized)
        );
        assert_eq!(
            table.authenticate(raw_d, base_sec),
            Err(OpenAiErrorKind::KeyExpired)
        );

        let idx_a = table.authenticate(raw_a, base_sec + 9_999_999_999).unwrap();
        assert!(!table.is_model_id_allowed(idx_a, 0));
        assert!(!table.is_model_id_allowed(idx_a, 1));
        assert_eq!(table.entries[idx_a as usize].tokens_5h_limit, 0);

        let idx_b = table.authenticate(raw_b, base_sec + 3_999).unwrap();
        assert!(table.is_model_id_allowed(idx_b, 0));
        assert!(table.is_model_id_allowed(idx_b, 1));
        assert_eq!(
            table.authenticate(raw_b, base_sec + 4_000),
            Err(OpenAiErrorKind::KeyExpired)
        );

        let idx_c = table.authenticate(raw_c, base_sec).unwrap();
        assert!(!table.is_model_id_allowed(idx_c, 0));
        assert!(table.is_model_id_allowed(idx_c, 1));

        let mut hex_buf = [0u8; 32];
        let id = format_key_hash_id(&table.entries[idx_c as usize].key_hash, &mut hex_buf);
        assert_eq!(id.len(), 32);
    }
}
