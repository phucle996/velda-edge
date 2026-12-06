use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ptr::NonNull;

const HOST_PAGE_SIZE: usize = 4096;
const EMPTY_LABEL: u64 = 0;
const WILDCARD_LABEL: u64 = u64::MAX;
const OVERFLOW_LABEL: u64 = u64::MAX - 1;
const CONT_BIT: u64 = 1_u64 << 63;

#[inline(always)]
fn pack_u64_upper(b: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    let n = b.len().min(8);
    let mut i = 0;
    while i < n {
        buf[i] = b[i].to_ascii_uppercase();
        i += 1;
    }
    u64::from_le_bytes(buf)
}

#[inline(always)]
fn push_label_chunks(blocks: &mut [u64; 8], idx: &mut usize, seg: &[u8]) -> bool {
    if seg.is_empty() {
        return true;
    }
    let mut offset = 0;
    while offset < seg.len() {
        if *idx >= 8 {
            return false;
        }
        let end = (offset + 8).min(seg.len());
        let mut word = pack_u64_upper(&seg[offset..end]);
        if offset > 0 {
            word |= CONT_BIT;
        }
        blocks[*idx] = word;
        *idx += 1;
        offset = end;
    }
    true
}

#[repr(C, align(32))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct HostBlocks {
    pub(crate) blocks: [u64; 8],
}

const _: () = assert!(std::mem::size_of::<HostBlocks>() == 64);
const _: () = assert!(std::mem::align_of::<HostBlocks>() == 32);

impl HostBlocks {
    #[inline(always)]
    pub(crate) const fn is_empty(&self) -> bool {
        self.blocks[0] == EMPTY_LABEL
    }

    #[inline]
    pub(crate) fn parse(host: &str) -> Self {
        Self::parse_bytes(host.as_bytes())
    }

    #[inline]
    pub(crate) fn parse_bytes(host_bytes: &[u8]) -> Self {
        let bytes = clean_host_bytes(host_bytes);
        let len = bytes.len();
        if len == 0 {
            return Self::default();
        }

        let mut blocks = [EMPTY_LABEL; 8];
        let mut idx = 0usize;

        if bytes.contains(&b':') || !bytes.contains(&b'.') {
            if !push_label_chunks(&mut blocks, &mut idx, bytes) {
                blocks[7] = OVERFLOW_LABEL;
            }
            return Self { blocks };
        }

        let mut end = len;
        let mut i = len;
        while i > 0 {
            i -= 1;
            if bytes[i] == b'.' {
                let seg = &bytes[i + 1..end];
                if !push_label_chunks(&mut blocks, &mut idx, seg) {
                    blocks[7] = OVERFLOW_LABEL;
                    return Self { blocks };
                }
                end = i;
            }
        }

        if end > 0 && !push_label_chunks(&mut blocks, &mut idx, &bytes[..end]) {
            blocks[7] = OVERFLOW_LABEL;
        }

        Self { blocks }
    }
}

#[repr(C, align(32))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HostPattern {
    pub(crate) blocks: [u64; 8],
}

const _: () = assert!(std::mem::size_of::<HostPattern>() == 64);
const _: () = assert!(std::mem::align_of::<HostPattern>() == 32);

impl HostPattern {
    #[inline]
    pub(crate) fn compile(host: Option<&str>) -> Option<Self> {
        let host = host?;
        if host.is_empty() || host == "*" {
            return None;
        }

        let clean = clean_host_bytes(host.as_bytes());
        if clean.is_empty() || clean == b"*" {
            return None;
        }

        if let Some(suffix) = clean.strip_prefix(b"*.") {
            let mut blocks = HostBlocks::parse_bytes(suffix).blocks;
            if let Some(slot) = blocks.iter().position(|&b| b == EMPTY_LABEL) {
                blocks[slot] = WILDCARD_LABEL;
            } else {
                blocks[7] = OVERFLOW_LABEL;
            }
            Some(Self { blocks })
        } else {
            Some(Self {
                blocks: HostBlocks::parse_bytes(clean).blocks,
            })
        }
    }

    #[inline(always)]
    pub(crate) fn matches(&self, req: &HostBlocks) -> bool {
        if req.is_empty() || req.blocks[7] == OVERFLOW_LABEL {
            return false;
        }

        if match_blocks_fast(&req.blocks, &self.blocks) {
            return true;
        }

        match_wildcard_long_label(&req.blocks, &self.blocks)
    }
}

#[inline(always)]
fn match_blocks_fast(req: &[u64; 8], pat: &[u64; 8]) -> bool {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        // SAFETY: `target_feature = "avx2"` is statically enabled at compile time.
        unsafe { match_blocks_avx2(req, pat) }
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        match_blocks_swar(req, pat)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn match_blocks_avx2(req: &[u64; 8], pat: &[u64; 8]) -> bool {
    use std::arch::x86_64::*;

    if req[7] == OVERFLOW_LABEL {
        return false;
    }

    // SAFETY: Both `HostBlocks` and `HostPattern` are `#[repr(C, align(32))]` with 8 `u64`s (64 bytes).
    let r0 = unsafe { _mm256_load_si256(req.as_ptr() as *const __m256i) };
    let p0 = unsafe { _mm256_load_si256(pat.as_ptr() as *const __m256i) };
    let r1 = unsafe { _mm256_load_si256(req.as_ptr().add(4) as *const __m256i) };
    let p1 = unsafe { _mm256_load_si256(pat.as_ptr().add(4) as *const __m256i) };

    let zero = _mm256_setzero_si256();
    let wc = _mm256_set1_epi64x(WILDCARD_LABEL as i64);

    let eq0 = _mm256_cmpeq_epi64(r0, p0);
    let is_wc0 = _mm256_cmpeq_epi64(p0, wc);
    let r0_zero = _mm256_cmpeq_epi64(r0, zero);
    let wc_ok0 = _mm256_andnot_si256(r0_zero, is_wc0);
    let ok0 = _mm256_or_si256(eq0, wc_ok0);

    let eq1 = _mm256_cmpeq_epi64(r1, p1);
    let is_wc1 = _mm256_cmpeq_epi64(p1, wc);
    let r1_zero = _mm256_cmpeq_epi64(r1, zero);
    let wc_ok1 = _mm256_andnot_si256(r1_zero, is_wc1);
    let ok1 = _mm256_or_si256(eq1, wc_ok1);

    let both_ok = _mm256_and_si256(ok0, ok1);
    _mm256_movemask_epi8(both_ok) == -1
}

#[cfg(any(not(all(target_arch = "x86_64", target_feature = "avx2")), test))]
#[inline(always)]
fn match_blocks_swar(req: &[u64; 8], pat: &[u64; 8]) -> bool {
    if req[7] == OVERFLOW_LABEL {
        return false;
    }
    let mut ok = true;
    let mut i = 0;
    while i < 8 {
        let r = req[i];
        let p = pat[i];
        ok &= (r == p) | ((p == WILDCARD_LABEL) & (r != EMPTY_LABEL));
        i += 1;
    }
    ok
}

#[inline(never)]
fn match_wildcard_long_label(req: &[u64; 8], pat: &[u64; 8]) -> bool {
    let Some(wc_idx) = pat.iter().position(|&p| p == WILDCARD_LABEL) else {
        return false;
    };

    for i in 0..wc_idx {
        if req[i] != pat[i] {
            return false;
        }
    }

    if req[wc_idx] == EMPTY_LABEL || req[wc_idx] == OVERFLOW_LABEL {
        return false;
    }

    for &r in &req[wc_idx + 1..] {
        if r == EMPTY_LABEL {
            return true;
        }
        if r == OVERFLOW_LABEL || (r & CONT_BIT) == 0 {
            return false;
        }
    }
    true
}

#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HostTableHeader {
    count: u32,
    patterns_offset: u32,
    _pad: [u8; 56],
}

const _: () = assert!(std::mem::size_of::<HostTableHeader>() == 64);

#[derive(Debug)]
pub(crate) struct HostTable {
    ptr: NonNull<u8>,
    capacity: usize,
}

// SAFETY: `HostTable` owns its immutable page-aligned buffer; no interior mutability exists.
unsafe impl Send for HostTable {}
// SAFETY: Shared references only read immutable bytes within `[ptr, ptr + capacity)`.
unsafe impl Sync for HostTable {}

impl Drop for HostTable {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.capacity, HOST_PAGE_SIZE)
            .expect("HostTable layout must be valid");
        // SAFETY: `self.ptr` was allocated via `alloc_zeroed(layout)` and has not been freed.
        unsafe {
            dealloc(self.ptr.as_ptr(), layout);
        }
    }
}

impl Clone for HostTable {
    fn clone(&self) -> Self {
        let layout = Layout::from_size_align(self.capacity, HOST_PAGE_SIZE)
            .expect("HostTable layout must be valid");
        // SAFETY: `self.capacity` is a positive multiple of `HOST_PAGE_SIZE`.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).expect("HostTable clone allocation failed");
        // SAFETY: `self.ptr` and `ptr` are non-overlapping allocations of `self.capacity` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(self.ptr.as_ptr(), ptr.as_ptr(), self.capacity);
        }
        Self {
            ptr,
            capacity: self.capacity,
        }
    }
}

impl Default for HostTable {
    fn default() -> Self {
        Self::from_patterns(&[])
    }
}

impl HostTable {
    pub(crate) fn from_patterns(patterns: &[HostPattern]) -> Self {
        let patterns_offset = std::mem::size_of::<HostTableHeader>();
        let total_required = patterns_offset + std::mem::size_of_val(patterns);
        let pages = total_required.div_ceil(HOST_PAGE_SIZE).max(1);
        let capacity = pages * HOST_PAGE_SIZE;

        let layout = Layout::from_size_align(capacity, HOST_PAGE_SIZE)
            .expect("HostTable page layout must succeed");
        // SAFETY: `capacity >= HOST_PAGE_SIZE > 0` and `HOST_PAGE_SIZE` is a power of two.
        let raw = unsafe { alloc_zeroed(layout) };
        let ptr = NonNull::new(raw).expect("HostTable allocation failed");

        let header = HostTableHeader {
            count: patterns.len() as u32,
            patterns_offset: patterns_offset as u32,
            _pad: [0; 56],
        };

        // SAFETY: `base` is 4096-byte aligned with `capacity >= total_required`; header at 0 (64B)
        // and `patterns` at `patterns_offset` (64B, 32B-aligned) are non-overlapping.
        unsafe {
            let base = ptr.as_ptr();
            std::ptr::write(base as *mut HostTableHeader, header);
            if !patterns.is_empty() {
                std::ptr::copy_nonoverlapping(
                    patterns.as_ptr(),
                    base.add(patterns_offset) as *mut HostPattern,
                    patterns.len(),
                );
            }
        }

        Self { ptr, capacity }
    }

    #[inline(always)]
    pub(crate) fn patterns(&self) -> &[HostPattern] {
        // SAFETY: Offset 0 is 4096-byte aligned (>= 64) and initialized with `HostTableHeader`.
        let h = unsafe { &*(self.ptr.as_ptr() as *const HostTableHeader) };
        if h.count == 0 {
            return &[];
        }
        // SAFETY: `patterns_offset` (64) is 32-byte aligned and holds `h.count` initialized `HostPattern`s.
        unsafe {
            std::slice::from_raw_parts(
                self.ptr.as_ptr().add(h.patterns_offset as usize) as *const HostPattern,
                h.count as usize,
            )
        }
    }

    #[inline(always)]
    pub(crate) fn matches(&self, host_id: u16, req: &HostBlocks) -> bool {
        let patterns = self.patterns();
        let idx = host_id as usize;
        if idx >= patterns.len() {
            return false;
        }
        patterns[idx].matches(req)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompiledHost {
    Any,
    Pattern(HostPattern),
}

impl CompiledHost {
    #[inline]
    pub(crate) fn compile(host: Option<&str>) -> Self {
        match HostPattern::compile(host) {
            Some(pat) => Self::Pattern(pat),
            None => Self::Any,
        }
    }

    #[inline(always)]
    pub(crate) const fn as_pattern(&self) -> Option<HostPattern> {
        match self {
            Self::Any => None,
            Self::Pattern(p) => Some(*p),
        }
    }

    #[cfg(test)]
    #[inline(always)]
    fn matches(&self, req: &HostBlocks) -> bool {
        match self {
            Self::Any => true,
            Self::Pattern(p) => p.matches(req),
        }
    }
}

#[inline]
fn swar_find_colon(bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    let mut i = 0;

    while i + 8 <= len {
        let w = u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        let x = w ^ 0x3A3A_3A3A_3A3A_3A3A_u64;
        let has_zero = (x.wrapping_sub(0x0101_0101_0101_0101_u64)) & !x & 0x8080_8080_8080_8080_u64;
        if has_zero != 0 {
            return Some(i + (has_zero.trailing_zeros() / 8) as usize);
        }
        i += 8;
    }

    if i + 4 <= len {
        let w = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let x = w ^ 0x3A3A_3A3A_u32;
        let has_zero = (x.wrapping_sub(0x0101_0101_u32)) & !x & 0x8080_8080_u32;
        if has_zero != 0 {
            return Some(i + (has_zero.trailing_zeros() / 8) as usize);
        }
        i += 4;
    }

    while i < len {
        if bytes[i] == b':' {
            return Some(i);
        }
        i += 1;
    }

    None
}

#[inline]
pub(crate) fn clean_host_bytes(bytes: &[u8]) -> &[u8] {
    if bytes.first() == Some(&b'[') {
        // SAFETY: `bytes.first()` is `Some(_)`, so `bytes.len() >= 1`.
        let tail = unsafe { bytes.get_unchecked(1..) };
        if let Some(pos) = tail.iter().position(|&b| b == b']') {
            // SAFETY: `pos` is a valid index returned by `tail.iter().position(...)`.
            unsafe { tail.get_unchecked(..pos) }
        } else {
            bytes
        }
    } else if let Some(first_colon) = swar_find_colon(bytes) {
        // SAFETY: `swar_find_colon` only returns `Some(idx)` with `idx < bytes.len()`.
        let rest = unsafe { bytes.get_unchecked(first_colon + 1..) };
        if swar_find_colon(rest).is_some() {
            bytes
        } else {
            // SAFETY: `first_colon < bytes.len()`.
            unsafe { bytes.get_unchecked(..first_colon) }
        }
    } else {
        bytes
    }
}

#[inline]
pub(crate) fn clean_host(host: &str) -> &str {
    let cleaned = clean_host_bytes(host.as_bytes());
    // SAFETY: `clean_host_bytes` only splits at ASCII delimiters `b'['`, `b']'`, and `b':'`,
    // which are 1-byte UTF-8 code points and never split multi-byte UTF-8 characters.
    unsafe { std::str::from_utf8_unchecked(cleaned) }
}

#[inline]
pub(crate) fn host_specificity(host: Option<&str>) -> u8 {
    match host {
        Some("*") | None => 0,
        Some(h) if clean_host(h).starts_with("*.") => 1,
        Some(_) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_host_cases() {
        assert_eq!(clean_host("example.com"), "example.com");
        assert_eq!(clean_host("example.com:8080"), "example.com");
        assert_eq!(clean_host("[::1]"), "::1");
        assert_eq!(clean_host("[::1]:8080"), "::1");
        assert_eq!(clean_host("[2001:db8::1]:443"), "2001:db8::1");
    }

    #[test]
    fn parse_blocks() {
        let rev = HostBlocks::parse("api.velda.io");
        assert_eq!(rev.blocks[0], pack_u64_upper(b"io"));
        assert_eq!(rev.blocks[1], pack_u64_upper(b"velda"));
        assert_eq!(rev.blocks[2], pack_u64_upper(b"api"));
        assert_eq!(rev.blocks[3], EMPTY_LABEL);

        let long_a = HostBlocks::parse("abcdefghi");
        let two_labels = HostBlocks::parse("i.abcdefgh");
        assert_ne!(long_a, two_labels);
    }

    #[test]
    fn host_matching() {
        let any = CompiledHost::compile(None);
        let any_star = CompiledHost::compile(Some("*"));
        let exact = CompiledHost::compile(Some("api.example.com"));
        let wildcard = CompiledHost::compile(Some("*.example.com"));

        let req_api = HostBlocks::parse("api.example.com:8080");
        let req_upper = HostBlocks::parse("API.EXAMPLE.COM");
        let req_sub = HostBlocks::parse("sub.api.example.com");
        let req_root = HostBlocks::parse("example.com");
        let req_other = HostBlocks::parse("api.other.com");
        let req_long_sub = HostBlocks::parse("very-long-subdomain.example.com");
        let req_two_long = HostBlocks::parse("a.very-long-subdomain.example.com");

        assert!(any.matches(&req_api));
        assert!(any_star.matches(&req_api));

        assert!(exact.matches(&req_api));
        assert!(exact.matches(&req_upper));
        assert!(!exact.matches(&req_sub));
        assert!(!exact.matches(&req_root));
        assert!(!exact.matches(&req_other));

        assert!(wildcard.matches(&req_api));
        assert!(wildcard.matches(&req_long_sub));
        assert!(!wildcard.matches(&req_sub));
        assert!(!wildcard.matches(&req_two_long));
        assert!(!wildcard.matches(&req_root));
        assert!(!wildcard.matches(&req_other));

        assert_eq!(host_specificity(Some("api.velda.io")), 2);
        assert_eq!(host_specificity(Some("*.velda.io")), 1);
        assert_eq!(host_specificity(Some("*")), 0);
        assert_eq!(host_specificity(None), 0);

        let exact_long = HostPattern::compile(Some("authentication.velda.com")).unwrap();
        assert!(exact_long.matches(&HostBlocks::parse("authentication.velda.com")));
        assert!(!exact_long.matches(&HostBlocks::parse("cation.authenti.velda.com")));

        let pat = HostPattern::compile(Some("*.b.c.d.e.f.g.h")).unwrap();
        assert_eq!(pat.blocks[7], WILDCARD_LABEL);
        assert!(pat.matches(&HostBlocks::parse("a.b.c.d.e.f.g.h")));
        let overflow_9 = HostBlocks::parse("x.a.b.c.d.e.f.g.h");
        assert_eq!(overflow_9.blocks[7], OVERFLOW_LABEL);
        assert!(!pat.matches(&overflow_9));
    }

    #[test]
    fn avx2_swar_equiv() {
        let patterns = [
            "api.velda.io",
            "*.velda.io",
            "*.abc.velda.com",
            "*.b.c.d.e.f.g.h",
            "authentication.velda.com",
            "localhost",
            "[::1]:8080",
        ];
        let requests = [
            "api.velda.io",
            "API.VELDA.IO:443",
            "sub.api.velda.io",
            "velda.io",
            "node.abc.velda.com",
            "abc.velda.com",
            "evil.node.abc.velda.com",
            "a.b.c.d.e.f.g.h",
            "x.a.b.c.d.e.f.g.h",
            "authentication.velda.com",
            "cation.authenti.velda.com",
            "very-long-subdomain-label.velda.io",
            "localhost",
            "127.0.0.1:8080",
            "[::1]:443",
            "",
        ];

        for pat_str in patterns {
            let pat = HostPattern::compile(Some(pat_str)).unwrap();
            for req_str in requests {
                let req = HostBlocks::parse(req_str);
                let swar_res = match_blocks_swar(&req.blocks, &pat.blocks);
                #[cfg(target_arch = "x86_64")]
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: AVX2 support verified dynamically above; both structs are 32-byte aligned.
                    let avx2_res = unsafe { match_blocks_avx2(&req.blocks, &pat.blocks) };
                    assert_eq!(avx2_res, swar_res, "pat={pat_str:?} req={req_str:?}");
                }
            }
        }
    }

    #[test]
    fn host_table_layout() {
        let p0 = HostPattern::compile(Some("api.velda.io")).unwrap();
        let p1 = HostPattern::compile(Some("*.velda.io")).unwrap();
        let table = HostTable::from_patterns(&[p0, p1]);

        assert_eq!((table.ptr.as_ptr() as usize) % HOST_PAGE_SIZE, 0);
        assert_eq!(table.capacity % HOST_PAGE_SIZE, 0);
        assert_eq!(table.patterns().len(), 2);

        let req = HostBlocks::parse("api.velda.io");
        assert!(table.matches(0, &req));
        assert!(table.matches(1, &req));
        assert!(!table.matches(2, &req));
    }
}
