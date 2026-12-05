use http::HeaderName;
use velda_core::L7Request;

const GOLDEN_RATIO_64: u64 = 0x9e37_79b9_7f4a_7c15;
const MIX_C1: u64 = 0xbf58_476d_1ce4_e5b9;
const MIX_C2: u64 = 0x94d0_49bb_1331_11eb;

#[inline(always)]
fn splitmix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(MIX_C1);
    x = (x ^ (x >> 27)).wrapping_mul(MIX_C2);
    x ^ (x >> 31)
}

#[inline(always)]
pub(crate) fn swar_hash64(seed: u64, bytes: &[u8]) -> u64 {
    let mut acc = seed ^ (bytes.len() as u64).wrapping_mul(GOLDEN_RATIO_64);
    let (chunks, tail) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        acc = splitmix64(acc ^ word);
    }
    if !tail.is_empty() {
        let mut last = 0u64;
        for (i, &b) in tail.iter().enumerate() {
            last |= (b as u64) << (i * 8);
        }
        acc = splitmix64(acc ^ last);
    }
    acc ^ (acc >> 33)
}

#[inline(always)]
pub const fn hash_to_permille(hash: u64) -> u32 {
    (((hash as u128).wrapping_mul(1000)) >> 64) as u32
}

#[inline]
fn extract_header_bytes<'a>(req: &'a L7Request, hdr: &HeaderName) -> Option<&'a [u8]> {
    for val in req.headers.get_all(hdr) {
        let trimmed = val.as_bytes().trim_ascii();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

#[inline]
pub(crate) fn evaluate_permille(req: &L7Request, hash_headers: &[HeaderName]) -> Option<u32> {
    if hash_headers.is_empty() {
        return None;
    }

    let mut acc = GOLDEN_RATIO_64;
    for (idx, hdr) in hash_headers.iter().enumerate() {
        let bytes = extract_header_bytes(req, hdr)?;
        acc = splitmix64(acc ^ ((idx as u64) << 32) ^ (bytes.len() as u64).wrapping_add(1));
        acc = swar_hash64(acc, bytes);
    }
    Some(hash_to_permille(acc))
}
