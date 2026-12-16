use std::num::NonZeroU64;

use sha2::{Digest, Sha256};

use crate::OVERDRAFT_DENOM;
use crate::error::OpenAiErrorKind;

const EMPTY_SLOT: u32 = u32::MAX;
const MAX_BOUNDED_LIMIT: u64 = (i64::MAX / 4) as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenLimit(Option<NonZeroU64>);

impl TokenLimit {
    pub const UNLIMITED: Self = Self(None);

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

    #[inline(always)]
    pub const fn overdraft_cap(self) -> i64 {
        match self.0 {
            Some(n) => (n.get() / OVERDRAFT_DENOM) as i64,
            None => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiKeySpec {
    pub id: String,
    pub key_hash: [u8; 32],
    pub enabled: bool,
    pub expires_at_unix: u64,
    pub allow_all_models: bool,
    pub allowed_models: Vec<String>,
    pub tokens_5h_limit: u64,
    pub tokens_7d_limit: u64,
    pub max_inflight: u32,
}

#[derive(Debug)]
#[repr(C, align(64))]
pub struct AiKeyEntry {
    pub key_hash: [u8; 32],
    pub expires_at_unix: u64,
    pub allowed_models: Box<[Box<[u8]>]>,
    pub enabled: bool,
    pub allow_all_models: bool,
    pub id: Box<str>,
    pub tokens_5h_limit: TokenLimit,
    pub tokens_7d_limit: TokenLimit,
    pub max_inflight: u32,
}

#[derive(Debug)]
#[repr(C, align(64))]
pub struct AiKeyTable {
    slots: Box<[u32]>,
    entries: Box<[AiKeyEntry]>,
    mask: usize,
}

const _: () = {
    assert!(std::mem::align_of::<AiKeyEntry>() == 64);
    assert!(std::mem::size_of::<AiKeyEntry>() == 128);
    assert!(std::mem::offset_of!(AiKeyEntry, key_hash) == 0);
    assert!(std::mem::offset_of!(AiKeyEntry, allow_all_models) < 64);
    assert!(std::mem::align_of::<AiKeyTable>() == 64);
    assert!(std::mem::size_of::<AiKeyTable>() == 64);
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

impl AiKeyTable {
    pub fn build(specs: &[AiKeySpec]) -> Self {
        let count = specs.len();
        if count == 0 {
            return Self {
                entries: Box::new([]),
                slots: Box::new([EMPTY_SLOT]),
                mask: 0,
            };
        }
        let cap = (count * 2).next_power_of_two().max(8);
        let mask = cap - 1;
        let mut slots = vec![EMPTY_SLOT; cap];
        let mut entries = Vec::with_capacity(count);

        for (idx, spec) in specs.iter().enumerate() {
            let mut models: Vec<Box<[u8]>> = spec
                .allowed_models
                .iter()
                .map(|m| m.trim())
                .filter(|m| !m.is_empty())
                .map(|m| m.as_bytes().to_vec().into_boxed_slice())
                .collect();
            models.sort_unstable();
            models.dedup();

            entries.push(AiKeyEntry {
                id: spec.id.clone().into_boxed_str(),
                key_hash: spec.key_hash,
                enabled: spec.enabled,
                expires_at_unix: spec.expires_at_unix,
                allow_all_models: spec.allow_all_models,
                allowed_models: models.into_boxed_slice(),
                tokens_5h_limit: TokenLimit::from_raw(spec.tokens_5h_limit),
                tokens_7d_limit: TokenLimit::from_raw(spec.tokens_7d_limit),
                max_inflight: spec.max_inflight,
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
            mask,
        }
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline(always)]
    pub fn entries(&self) -> &[AiKeyEntry] {
        &self.entries
    }

    #[inline(always)]
    pub fn entry(&self, idx: u32) -> Option<&AiKeyEntry> {
        self.entries.get(idx as usize)
    }

    pub fn authenticate_hash(
        &self,
        key_hash: &[u8; 32],
        now_unix: u64,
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
                if !entry.enabled {
                    return Err(OpenAiErrorKind::KeyDisabled);
                }
                if entry.expires_at_unix != 0 && now_unix >= entry.expires_at_unix {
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
    pub fn authenticate(&self, bearer_token: &[u8], now_unix: u64) -> Result<u32, OpenAiErrorKind> {
        let digest = sha256_token(bearer_token);
        self.authenticate_hash(&digest, now_unix)
    }

    #[inline]
    pub fn is_model_allowed(&self, key_idx: u32, model: &[u8]) -> bool {
        let Some(entry) = self.entries.get(key_idx as usize) else {
            return false;
        };
        if entry.allow_all_models {
            return true;
        }
        if entry.allowed_models.is_empty() {
            return false;
        }
        entry
            .allowed_models
            .binary_search_by(|m| m.as_ref().cmp(model))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::OpenAiErrorKind;

    #[test]
    fn auth_allowlist_fail_closed() {
        let raw_a = b"vda_alpha000000000000";
        let raw_b = b"vda_full0000000000000";
        let table = AiKeyTable::build(&[
            AiKeySpec {
                id: "k-empty".into(),
                key_hash: sha256_token(raw_a),
                enabled: true,
                expires_at_unix: 0,
                allow_all_models: false,
                allowed_models: vec![],
                tokens_5h_limit: 0,
                tokens_7d_limit: 1000,
                max_inflight: 2,
            },
            AiKeySpec {
                id: "k-full".into(),
                key_hash: sha256_token(raw_b),
                enabled: true,
                expires_at_unix: 5000,
                allow_all_models: true,
                allowed_models: vec![],
                tokens_5h_limit: 100_000,
                tokens_7d_limit: 0,
                max_inflight: 0,
            },
        ]);

        assert_eq!(
            extract_bearer(b"Bearer vda_alpha000000000000"),
            Some(&raw_a[..])
        );
        let idx_a = table.authenticate(raw_a, 1000).unwrap();
        assert!(!table.is_model_allowed(idx_a, b"gpt-4o"));
        assert!(table.entry(idx_a).unwrap().tokens_5h_limit.is_unlimited());

        let idx_b = table.authenticate(raw_b, 1000).unwrap();
        assert!(table.is_model_allowed(idx_b, b"any-model"));
        assert_eq!(
            table.authenticate(raw_b, 5000),
            Err(OpenAiErrorKind::KeyExpired)
        );
    }
}
