use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use velda_core::buffer::slab::{ArenaBackingKind, HUGE_PAGE_SIZE};

use crate::config::XdpConfig;
use crate::error::{Result, XdpError};

const BITS_PER_ATOMIC_WORD: usize = 64;

#[derive(Debug)]
enum UmemBacking {
    #[cfg(target_os = "linux")]
    MmapHuge {
        len: usize,
    },
    #[cfg(target_os = "linux")]
    MmapStandard {
        len: usize,
    },
    Heap(Layout),
}

#[derive(Debug)]
struct XdpSlabArenaInner {
    base_ptr: *mut u8,
    backing: UmemBacking,
    frame_size: usize,
    frame_count: u32,
    headroom: usize,
    header_workspace: usize,
    masks: Box<[AtomicU64]>,
    hint: AtomicUsize,
    used: AtomicUsize,
}

// SAFETY: `base_ptr` owns a dedicated allocation whose disjoint per-frame slices are synchronized
// via the atomic bitmask in `masks`.
unsafe impl Send for XdpSlabArenaInner {}
// SAFETY: Concurrent access to distinct frames is synchronized via `masks`; `base_ptr` is immutable
// until `Drop` runs when the final `Arc` reference is released.
unsafe impl Sync for XdpSlabArenaInner {}

impl Drop for XdpSlabArenaInner {
    fn drop(&mut self) {
        if self.base_ptr.is_null() {
            return;
        }
        match self.backing {
            #[cfg(target_os = "linux")]
            UmemBacking::MmapHuge { len } | UmemBacking::MmapStandard { len } => {
                // SAFETY: `base_ptr` and `len` came directly from a successful `libc::mmap` call
                // and no `XdpSlabLease` remains because `Arc<XdpSlabArenaInner>` reached refcount 0.
                unsafe {
                    libc::munmap(self.base_ptr as *mut libc::c_void, len);
                }
            }
            UmemBacking::Heap(layout) => {
                // SAFETY: `base_ptr` was allocated via `alloc_zeroed(layout)` and all leases have dropped.
                unsafe {
                    dealloc(self.base_ptr, layout);
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct XdpSlabArena {
    inner: Arc<XdpSlabArenaInner>,
}

#[cfg(all(target_arch = "x86_64", any(test, target_feature = "avx2")))]
#[target_feature(enable = "avx2")]
unsafe fn scan_avx2_256_inner(words: &[AtomicU64], start: usize) -> Option<usize> {
    use core::arch::x86_64::*;
    let len = words.len();
    let num_quads = len / 4;
    let start_quad = (start / 4) % num_quads;
    let all_ones = _mm256_set1_epi64x(-1);

    for quad in 0..num_quads {
        let quad_idx = (start_quad + quad) % num_quads;
        let base_word = quad_idx * 4;
        // SAFETY: `base_word + 4 <= num_quads * 4 <= words.len()`, and `AtomicU64` has the same
        // representation as `u64`; relaxed non-atomic-free-hint load is re-verified via CAS.
        unsafe {
            let ptr = words.as_ptr().add(base_word) as *const __m256i;
            let ymm = _mm256_loadu_si256(ptr);
            let cmp = _mm256_cmpeq_epi64(ymm, all_ones);
            let mask = _mm256_movemask_pd(_mm256_castsi256_pd(cmp));
            if mask != 0x0F {
                let free_lane = (!mask & 0x0F).trailing_zeros() as usize;
                return Some(base_word + free_lane);
            }
        }
    }
    ((num_quads * 4)..len).find(|&i| words[i].load(Ordering::Relaxed) != !0u64)
}

#[cfg(all(target_arch = "x86_64", any(test, target_feature = "avx2")))]
fn scan_avx2_256(words: &[AtomicU64], start: usize) -> Option<usize> {
    if words.len() >= 4 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: Verified `avx2` support at runtime and `words.len() >= 4` so `num_quads >= 1`.
        unsafe { scan_avx2_256_inner(words, start) }
    } else {
        scan_swar_64(words, start)
    }
}

#[cfg(all(target_arch = "x86_64", any(test, not(target_feature = "avx2"))))]
#[target_feature(enable = "sse2")]
unsafe fn scan_sse2_128_inner(words: &[AtomicU64], start: usize) -> Option<usize> {
    use core::arch::x86_64::*;
    let len = words.len();
    let num_pairs = len / 2;
    let start_pair = (start / 2) % num_pairs;
    let all_ones = _mm_set1_epi32(-1);

    for pair in 0..num_pairs {
        let pair_idx = (start_pair + pair) % num_pairs;
        let base_word = pair_idx * 2;
        // SAFETY: `base_word + 2 <= num_pairs * 2 <= words.len()`.
        unsafe {
            let ptr = words.as_ptr().add(base_word) as *const __m128i;
            let xmm = _mm_loadu_si128(ptr);
            let cmp = _mm_cmpeq_epi32(xmm, all_ones);
            let mask = _mm_movemask_ps(_mm_castsi128_ps(cmp));
            if mask != 0x0F {
                return if (mask & 0x03) != 0x03 {
                    Some(base_word)
                } else {
                    Some(base_word + 1)
                };
            }
        }
    }
    ((num_pairs * 2)..len).find(|&i| words[i].load(Ordering::Relaxed) != !0u64)
}

#[cfg(all(target_arch = "x86_64", any(test, not(target_feature = "avx2"))))]
fn scan_sse2_128(words: &[AtomicU64], start: usize) -> Option<usize> {
    if words.len() >= 2 {
        // SAFETY: SSE2 is architecturally mandatory on x86_64 and `words.len() >= 2`.
        unsafe { scan_sse2_128_inner(words, start) }
    } else {
        scan_swar_64(words, start)
    }
}

fn scan_swar_64(words: &[AtomicU64], start: usize) -> Option<usize> {
    let len = words.len();
    if len == 0 {
        return None;
    }
    if len < 4 {
        for i in 0..len {
            let idx = (start + i) % len;
            if words[idx].load(Ordering::Relaxed) != !0u64 {
                return Some(idx);
            }
        }
        return None;
    }

    let num_quads = len / 4;
    let start_quad = (start / 4) % num_quads;

    for quad in 0..num_quads {
        let quad_idx = (start_quad + quad) % num_quads;
        let b = quad_idx * 4;
        let w0 = words[b].load(Ordering::Relaxed);
        let w1 = words[b + 1].load(Ordering::Relaxed);
        let w2 = words[b + 2].load(Ordering::Relaxed);
        let w3 = words[b + 3].load(Ordering::Relaxed);

        let full_01 = w0 & w1;
        let full_23 = w2 & w3;
        if (full_01 & full_23) == !0u64 {
            continue;
        }
        if full_01 != !0u64 {
            return Some(if w0 != !0u64 { b } else { b + 1 });
        }
        return Some(if w2 != !0u64 { b + 2 } else { b + 3 });
    }
    ((num_quads * 4)..len).find(|&i| words[i].load(Ordering::Relaxed) != !0u64)
}

#[inline]
fn scan_available_word(words: &[AtomicU64], start: usize) -> Option<usize> {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        scan_avx2_256(words, start)
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        scan_sse2_128(words, start)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        scan_swar_64(words, start)
    }
}

impl XdpSlabArena {
    pub fn new(config: &XdpConfig) -> Result<Self> {
        let frame_size = config.frame_size;
        let frame_count = config.frame_count;
        if config.headroom.saturating_add(config.header_workspace) > frame_size {
            return Err(XdpError::UmemAllocation(format!(
                "headroom ({}) + header_workspace ({}) exceeds frame_size ({frame_size})",
                config.headroom, config.header_workspace
            )));
        }
        let total_bytes = frame_size
            .checked_mul(frame_count as usize)
            .ok_or_else(|| XdpError::UmemAllocation("UMEM size overflow".to_string()))?;

        if total_bytes == 0 || !total_bytes.is_power_of_two() {
            return Err(XdpError::UmemAllocation(format!(
                "Total UMEM size ({total_bytes} bytes) must be a non-zero power of two for bitwise ring masking"
            )));
        }

        let mut allocated_ptr: *mut u8 = std::ptr::null_mut();
        let mut allocated_backing: Option<UmemBacking> = None;

        #[cfg(target_os = "linux")]
        {
            let huge_bytes = (total_bytes + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1);
            const MAP_HUGE_2MB: libc::c_int = 21 << 26;
            let mmap_flags =
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_HUGETLB | MAP_HUGE_2MB;
            // SAFETY: Anonymous private mmap with valid length `huge_bytes > 0` and fd -1.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    huge_bytes,
                    libc::PROT_READ | libc::PROT_WRITE,
                    mmap_flags,
                    -1,
                    0,
                )
            };

            if ptr != libc::MAP_FAILED && !ptr.is_null() {
                allocated_ptr = ptr as *mut u8;
                allocated_backing = Some(UmemBacking::MmapHuge { len: huge_bytes });
            } else {
                let std_flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
                // SAFETY: Anonymous private mmap with valid length `huge_bytes > 0` and fd -1.
                let ptr = unsafe {
                    libc::mmap(
                        std::ptr::null_mut(),
                        huge_bytes,
                        libc::PROT_READ | libc::PROT_WRITE,
                        std_flags,
                        -1,
                        0,
                    )
                };

                if ptr != libc::MAP_FAILED && !ptr.is_null() {
                    allocated_ptr = ptr as *mut u8;
                    allocated_backing = Some(UmemBacking::MmapStandard { len: huge_bytes });
                }
            }
        }

        let (base_ptr, backing) = match (allocated_ptr.is_null(), allocated_backing) {
            (false, Some(b)) => (allocated_ptr, b),
            _ => {
                let layout = Layout::from_size_align(total_bytes, 4096)
                    .map_err(|e| XdpError::UmemAllocation(e.to_string()))?;
                // SAFETY: `total_bytes > 0` and `4096` is a valid power-of-two alignment.
                let raw_ptr = unsafe { alloc_zeroed(layout) };
                if raw_ptr.is_null() {
                    return Err(XdpError::UmemAllocation(format!(
                        "Failed to allocate {total_bytes} bytes of contiguous page-aligned memory for UMEM"
                    )));
                }
                (raw_ptr, UmemBacking::Heap(layout))
            }
        };

        // QUIRK: Fault every 4KB page eagerly so kernel MMU maps physical frames before DMA/hot-path access.
        let mut page_offset = 0;
        while page_offset < total_bytes {
            // SAFETY: `base_ptr` is uniquely owned and `page_offset < total_bytes` within the allocation.
            unsafe {
                std::ptr::write_volatile(base_ptr.add(page_offset), 0);
            }
            page_offset += 4096;
        }

        let num_words = (frame_count as usize).div_ceil(BITS_PER_ATOMIC_WORD);
        let masks: Vec<AtomicU64> = (0..num_words).map(|_| AtomicU64::new(0)).collect();

        Ok(Self {
            inner: Arc::new(XdpSlabArenaInner {
                base_ptr,
                backing,
                frame_size,
                frame_count,
                headroom: config.headroom,
                header_workspace: config.header_workspace,
                masks: masks.into_boxed_slice(),
                hint: AtomicUsize::new(0),
                used: AtomicUsize::new(0),
            }),
        })
    }

    #[inline(always)]
    pub fn backing_kind(&self) -> ArenaBackingKind {
        match self.inner.backing {
            #[cfg(target_os = "linux")]
            UmemBacking::MmapHuge { .. } => ArenaBackingKind::HugePages,
            #[cfg(target_os = "linux")]
            UmemBacking::MmapStandard { .. } => ArenaBackingKind::ContiguousMmap,
            UmemBacking::Heap(_) => ArenaBackingKind::Heap,
        }
    }

    #[inline(always)]
    pub fn is_huge_pages(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(self.inner.backing, UmemBacking::MmapHuge { .. })
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn lease(&self) -> Result<XdpSlabLease> {
        let words = &self.inner.masks;
        let num_words = words.len();
        if num_words == 0 {
            return Err(XdpError::RingFull {
                ring_name: "UMEM Arena",
                capacity: self.inner.frame_count,
            });
        }

        let mut scan_start = self.inner.hint.load(Ordering::Relaxed) % num_words;
        // SAFETY: `scan_start < num_words` so `words.as_ptr().add(scan_start)` is in-bounds.
        velda_core::buffer::slab::prefetch_l2_range(
            unsafe { words.as_ptr().add(scan_start) as *const u8 },
            std::mem::size_of_val(words).min(256),
        );

        let mut attempts = 0;
        while attempts < num_words {
            let Some(word_idx) = scan_available_word(words, scan_start) else {
                break;
            };

            let atomic_word = &words[word_idx];
            let mut current = atomic_word.load(Ordering::Acquire);

            while current != !0u64 {
                let bit = (!current).trailing_zeros();
                if bit >= BITS_PER_ATOMIC_WORD as u32 {
                    break;
                }

                let frame_idx = (word_idx * BITS_PER_ATOMIC_WORD + bit as usize) as u32;
                if frame_idx >= self.inner.frame_count {
                    break;
                }

                let new_val = current | (1u64 << bit);
                match atomic_word.compare_exchange_weak(
                    current,
                    new_val,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => {
                        self.inner.used.fetch_add(1, Ordering::Relaxed);
                        self.inner.hint.store(word_idx, Ordering::Relaxed);
                        if self.inner.header_workspace > 0 {
                            let ws_offset = (frame_idx as usize) * self.inner.frame_size
                                + self.inner.frame_size
                                - self.inner.header_workspace;
                            // SAFETY: `frame_idx < frame_count` and `header_workspace <= frame_size`.
                            velda_core::buffer::slab::prefetch_l2_range(
                                unsafe { self.inner.base_ptr.add(ws_offset) },
                                self.inner.header_workspace,
                            );
                        }
                        return Ok(XdpSlabLease::new(self.inner.clone(), frame_idx, 0));
                    }
                    Err(actual) => current = actual,
                }
            }

            scan_start = (word_idx + 1) % num_words;
            attempts += 1;
        }

        Err(XdpError::RingFull {
            ring_name: "UMEM Arena",
            capacity: self.inner.frame_count,
        })
    }

    pub fn lease_by_index(&self, frame_idx: u32, payload_len: usize) -> Result<XdpSlabLease> {
        if frame_idx >= self.inner.frame_count {
            return Err(XdpError::UmemAllocation(format!(
                "Frame index {frame_idx} exceeds UMEM arena capacity ({})",
                self.inner.frame_count
            )));
        }

        let max_payload = self
            .inner
            .frame_size
            .saturating_sub(self.inner.headroom + self.inner.header_workspace);
        let payload_len = payload_len.min(max_payload);

        let word_idx = (frame_idx as usize) / BITS_PER_ATOMIC_WORD;
        let bit = (frame_idx as usize) % BITS_PER_ATOMIC_WORD;
        let atomic_word = &self.inner.masks[word_idx];

        let mut current = atomic_word.load(Ordering::Acquire);
        loop {
            if current & (1u64 << bit) != 0 {
                break;
            }
            let new_val = current | (1u64 << bit);
            match atomic_word.compare_exchange_weak(
                current,
                new_val,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.inner.used.fetch_add(1, Ordering::Relaxed);
                    break;
                }
                Err(actual) => current = actual,
            }
        }

        let frame_base = (frame_idx as usize) * self.inner.frame_size;
        if payload_len > 0 {
            // SAFETY: `frame_idx < frame_count` and `headroom + payload_len <= frame_size`.
            velda_core::buffer::slab::prefetch_l3_range(
                unsafe { self.inner.base_ptr.add(frame_base + self.inner.headroom) },
                payload_len,
            );
        }
        if self.inner.header_workspace > 0 {
            // SAFETY: `frame_idx < frame_count` and `header_workspace <= frame_size`.
            velda_core::buffer::slab::prefetch_l2_range(
                unsafe {
                    self.inner
                        .base_ptr
                        .add(frame_base + self.inner.frame_size - self.inner.header_workspace)
                },
                self.inner.header_workspace,
            );
        }

        Ok(XdpSlabLease::new(
            self.inner.clone(),
            frame_idx,
            payload_len,
        ))
    }

    pub fn fill_all_addresses(&self) -> Vec<u64> {
        let frame_size = self.inner.frame_size as u64;
        (0..self.inner.frame_count as u64)
            .map(|idx| idx * frame_size)
            .collect()
    }

    #[inline]
    pub fn base_ptr(&self) -> *mut u8 {
        self.inner.base_ptr
    }

    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.inner.frame_size * (self.inner.frame_count as usize)
    }

    #[inline]
    pub fn frame_size(&self) -> usize {
        self.inner.frame_size
    }

    #[inline]
    pub fn frame_count(&self) -> u32 {
        self.inner.frame_count
    }

    #[inline]
    pub fn leased_count(&self) -> usize {
        self.inner.used.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn available_count(&self) -> usize {
        (self.inner.frame_count as usize).saturating_sub(self.leased_count())
    }
}

pub struct XdpSlabLease {
    inner: Arc<XdpSlabArenaInner>,
    frame_idx: u32,
    payload_len: usize,
}

impl XdpSlabLease {
    #[inline]
    fn new(inner: Arc<XdpSlabArenaInner>, frame_idx: u32, payload_len: usize) -> Self {
        Self {
            inner,
            frame_idx,
            payload_len,
        }
    }

    #[inline]
    pub fn frame_idx(&self) -> u32 {
        self.frame_idx
    }

    #[inline]
    pub fn umem_offset(&self) -> u64 {
        (self.frame_idx as u64) * (self.inner.frame_size as u64)
    }

    #[inline]
    pub fn payload_umem_addr(&self) -> u64 {
        self.umem_offset() + (self.inner.headroom as u64)
    }

    #[inline]
    pub fn payload_len(&self) -> usize {
        self.payload_len
    }

    #[inline]
    pub fn set_payload_len(&mut self, len: usize) {
        let max_payload = self
            .inner
            .frame_size
            .saturating_sub(self.inner.headroom + self.inner.header_workspace);
        self.payload_len = len.min(max_payload);
    }

    #[inline]
    pub fn headroom(&self) -> &[u8] {
        let offset = self.umem_offset() as usize;
        // SAFETY: This lease exclusively owns `frame_idx < frame_count` and `headroom <= frame_size`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts(ptr, self.inner.headroom)
        }
    }

    #[inline]
    pub fn headroom_mut(&mut self) -> &mut [u8] {
        let offset = self.umem_offset() as usize;
        // SAFETY: `&mut self` grants exclusive access to this lease's frame and `headroom <= frame_size`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts_mut(ptr, self.inner.headroom)
        }
    }

    #[inline]
    pub fn payload(&self) -> &[u8] {
        let offset = (self.umem_offset() as usize) + self.inner.headroom;
        // SAFETY: `headroom + payload_len <= frame_size` is maintained by construction and `set_payload_len`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts(ptr, self.payload_len)
        }
    }

    #[inline]
    pub fn payload_mut(&mut self) -> &mut [u8] {
        let offset = (self.umem_offset() as usize) + self.inner.headroom;
        // SAFETY: `&mut self` grants exclusive access and `headroom + payload_len <= frame_size`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts_mut(ptr, self.payload_len)
        }
    }

    #[inline]
    pub fn header_workspace(&self) -> &[u8] {
        let offset =
            (self.umem_offset() as usize) + self.inner.frame_size - self.inner.header_workspace;
        // SAFETY: `header_workspace <= frame_size` and this lease owns `frame_idx`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts(ptr, self.inner.header_workspace)
        }
    }

    #[inline]
    pub fn header_workspace_mut(&mut self) -> &mut [u8] {
        let offset =
            (self.umem_offset() as usize) + self.inner.frame_size - self.inner.header_workspace;
        // SAFETY: `&mut self` grants exclusive access and `header_workspace <= frame_size`.
        unsafe {
            let ptr = self.inner.base_ptr.add(offset);
            std::slice::from_raw_parts_mut(ptr, self.inner.header_workspace)
        }
    }

    #[inline]
    pub fn copy_payload_non_temporal(&mut self, src: &[u8]) {
        self.set_payload_len(src.len());
        let len = self.payload_len;
        if len == 0 {
            return;
        }
        let dst = self.payload_mut();
        velda_core::buffer::slab::copy_non_temporal(&src[..len], dst);
    }
}

impl Deref for XdpSlabLease {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.payload()
    }
}

impl DerefMut for XdpSlabLease {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.payload_mut()
    }
}

impl Drop for XdpSlabLease {
    fn drop(&mut self) {
        let word_idx = (self.frame_idx as usize) / BITS_PER_ATOMIC_WORD;
        let bit = (self.frame_idx as usize) % BITS_PER_ATOMIC_WORD;
        let atomic_word = &self.inner.masks[word_idx];

        // Release pairs with Acquire CAS in `lease`/`lease_by_index`.
        atomic_word.fetch_and(!(1u64 << bit), Ordering::Release);
        self.inner.used.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_XDP_HEADER_WORKSPACE, DEFAULT_XDP_HEADROOM};

    #[test]
    fn slab_lifecycle_and_exhaustion() {
        let config = XdpConfig::new("lo", 0).with_frame_count(64);
        let arena = XdpSlabArena::new(&config).unwrap();

        assert_eq!(arena.frame_count(), 64);
        assert_eq!(arena.available_count(), 64);
        assert_eq!(arena.leased_count(), 0);

        {
            let mut lease = arena.lease().unwrap();
            assert_eq!(lease.frame_idx(), 0);
            assert_eq!(lease.umem_offset(), 0);
            assert_eq!(lease.payload_umem_addr(), DEFAULT_XDP_HEADROOM as u64);
            assert_eq!(arena.leased_count(), 1);

            lease.set_payload_len(100);
            lease[0] = 0xAA;
            lease[99] = 0xBB;
            assert_eq!(lease.payload()[0], 0xAA);
            assert_eq!(lease.payload()[99], 0xBB);

            let ws = lease.header_workspace_mut();
            assert_eq!(ws.len(), DEFAULT_XDP_HEADER_WORKSPACE);
            ws[0] = 0x42;
            assert_eq!(lease.header_workspace()[0], 0x42);
        }

        assert_eq!(arena.leased_count(), 0);

        let mut leases: Vec<_> = (0..64).map(|_| arena.lease().unwrap()).collect();
        assert_eq!(arena.leased_count(), 64);
        assert_eq!(arena.available_count(), 0);
        assert!(arena.lease().is_err());

        leases.pop();
        assert_eq!(arena.available_count(), 1);
        assert!(arena.lease().is_ok());
    }

    #[test]
    fn scan_tiers_consistent() {
        let words: Vec<AtomicU64> = (0..8).map(|_| AtomicU64::new(!0u64)).collect();
        assert_eq!(scan_swar_64(&words, 0), None);
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(scan_sse2_128(&words, 0), None);
            assert_eq!(scan_avx2_256(&words, 0), None);
        }
        assert_eq!(scan_available_word(&words, 0), None);

        words[5].store(!(1u64 << 17), Ordering::Release);
        assert_eq!(scan_swar_64(&words, 0), Some(5));
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(scan_sse2_128(&words, 0), Some(5));
            assert_eq!(scan_avx2_256(&words, 0), Some(5));
        }
        assert_eq!(scan_available_word(&words, 0), Some(5));

        words[5].store(!0u64, Ordering::Release);
        words[2].store(!(1u64 << 3), Ordering::Release);
        assert_eq!(scan_swar_64(&words, 6), Some(2));
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(scan_sse2_128(&words, 6), Some(2));
            assert_eq!(scan_avx2_256(&words, 6), Some(2));
        }
        assert_eq!(scan_available_word(&words, 6), Some(2));
    }

    #[test]
    fn backing_kind() {
        let config = XdpConfig::new("lo", 0).with_frame_count(512);
        let arena = XdpSlabArena::new(&config).unwrap();

        assert_eq!(arena.frame_count(), 512);
        assert!(!arena.base_ptr().is_null());
        assert!(matches!(
            arena.backing_kind(),
            ArenaBackingKind::HugePages | ArenaBackingKind::ContiguousMmap | ArenaBackingKind::Heap
        ));
    }
}
