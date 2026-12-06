use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::config::RdmaConfig;
use crate::error::RdmaError;
use crate::ffi::IBV_ACCESS_LOCAL_WRITE;
use crate::verbs::device::RdmaDevice;
use crate::verbs::mr::MemoryRegion;
use crate::verbs::pd::ProtectionDomain;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RdmaSlabClass {
    Standard2K = 2048,
    Large64K = 65536,
}

pub const STANDARD_SLOT_SIZE_2K: usize = 2048;
pub const LARGE_SLOT_SIZE_64K: usize = 65536;
pub const RDMA_ARENA_PAGE_SIZE: usize = 4096;
const BITS_PER_ATOMIC_WORD: usize = 64;
const LARGE_SLOT_ALIGNMENT_MASK: usize = LARGE_SLOT_SIZE_64K - 1;

impl RdmaSlabClass {
    pub const STANDARD_2K_SIZE: usize = STANDARD_SLOT_SIZE_2K;
    pub const LARGE_64K_SIZE: usize = LARGE_SLOT_SIZE_64K;

    #[inline(always)]
    pub const fn byte_size(self) -> usize {
        self as usize
    }

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard2K => "Standard2K",
            Self::Large64K => "Large64K",
        }
    }

    #[inline(always)]
    pub const fn for_size(len: usize) -> Option<Self> {
        if len <= Self::STANDARD_2K_SIZE {
            Some(Self::Standard2K)
        } else if len <= Self::LARGE_64K_SIZE {
            Some(Self::Large64K)
        } else {
            None
        }
    }
}

pub const DEFAULT_STANDARD_SLOT_COUNT: usize = 2048;
pub const DEFAULT_LARGE_SLOT_COUNT: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RdmaSlabConfig {
    pub standard_count: usize,
    pub large_count: usize,
}

impl Default for RdmaSlabConfig {
    fn default() -> Self {
        Self {
            standard_count: DEFAULT_STANDARD_SLOT_COUNT,
            large_count: DEFAULT_LARGE_SLOT_COUNT,
        }
    }
}

impl RdmaSlabConfig {
    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.large_offset() + self.large_count * LARGE_SLOT_SIZE_64K
    }

    #[inline]
    pub fn large_offset(&self) -> usize {
        let standard_bytes = self.standard_count * STANDARD_SLOT_SIZE_2K;
        (standard_bytes + LARGE_SLOT_ALIGNMENT_MASK) & !LARGE_SLOT_ALIGNMENT_MASK
    }
}

struct RdmaSlabArenaInner {
    base_ptr: *mut u8,
    layout: Layout,
    mr: Option<MemoryRegion>,
    lkey: u32,
    config: RdmaSlabConfig,
    standard_masks: Box<[AtomicU64]>,
    large_masks: Box<[AtomicU64]>,
    standard_word_mask: usize,
    large_word_mask: usize,
    standard_hint: AtomicUsize,
    large_hint: AtomicUsize,
    standard_used: AtomicUsize,
    large_used: AtomicUsize,
}

// SAFETY: `base_ptr` memory is partitioned into disjoint slots allocated via atomic bitmaps;
// `RdmaSlabArenaInner` is only dropped after all `RdmaSlabLease` handles release their `Arc`.
unsafe impl Send for RdmaSlabArenaInner {}
// SAFETY: Concurrent slot allocation/freeing is synchronized by atomic bitmap CAS/fetch_and.
unsafe impl Sync for RdmaSlabArenaInner {}

impl Drop for RdmaSlabArenaInner {
    fn drop(&mut self) {
        self.mr.take();

        if !self.base_ptr.is_null() {
            // SAFETY: MR is deregistered and no leases remain; `base_ptr`/`layout` came from `alloc_zeroed`.
            unsafe {
                dealloc(self.base_ptr, self.layout);
            }
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[target_feature(enable = "avx2")]
unsafe fn scan_avx2_256_inner(
    words: &[AtomicU64],
    start: usize,
    _word_mask: usize,
) -> Option<usize> {
    use core::arch::x86_64::*;
    // SAFETY: Caller ensures `words.len() >= 4` is a power of two and CPU supports AVX2.
    unsafe {
        let num_chunks = words.len() / 4;
        let start_chunk = (start / 4) & (num_chunks - 1);
        let all_ones = _mm256_set1_epi64x(-1);

        for chunk in 0..num_chunks {
            let chunk_idx = (start_chunk + chunk) & (num_chunks - 1);
            let base_word = chunk_idx * 4;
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
    None
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
fn scan_avx2_256(words: &[AtomicU64], start: usize, word_mask: usize) -> Option<usize> {
    if words.len() < 4 {
        return scan_swar_64(words, start, word_mask);
    }
    // SAFETY: `words.len() >= 4` and AVX2 is enabled via `target_feature`.
    unsafe { scan_avx2_256_inner(words, start, word_mask) }
}

#[cfg(any(
    all(target_arch = "x86_64", not(target_feature = "avx2")),
    all(target_arch = "x86_64", test)
))]
fn scan_sse2_128(words: &[AtomicU64], start: usize, word_mask: usize) -> Option<usize> {
    use core::arch::x86_64::*;
    if words.len() < 2 {
        return scan_swar_64(words, start, word_mask);
    }
    let num_pairs = words.len() / 2;
    let start_pair = (start / 2) & (num_pairs - 1);
    // SAFETY: SSE2 is baseline on x86_64; `base_word + 1 < words.len()` for every pair.
    unsafe {
        let all_ones = _mm_set1_epi32(-1);
        for pair in 0..num_pairs {
            let pair_idx = (start_pair + pair) & (num_pairs - 1);
            let base_word = pair_idx * 2;
            let ptr = words.as_ptr().add(base_word) as *const __m128i;
            let xmm = _mm_loadu_si128(ptr);
            let cmp = _mm_cmpeq_epi32(xmm, all_ones);
            let mask = _mm_movemask_ps(_mm_castsi128_ps(cmp));
            if mask != 0x0F {
                return Some(if (mask & 0x03) != 0x03 {
                    base_word
                } else {
                    base_word + 1
                });
            }
        }
    }
    None
}

fn scan_swar_64(words: &[AtomicU64], start: usize, word_mask: usize) -> Option<usize> {
    let len = words.len();
    if len < 4 || (len & 3) != 0 {
        for i in 0..len {
            let idx = (start + i) & word_mask;
            if words[idx].load(Ordering::Relaxed) != !0u64 {
                return Some(idx);
            }
        }
        return None;
    }

    let num_quads = len / 4;
    let start_quad = (start / 4) & (num_quads - 1);

    for quad in 0..num_quads {
        let quad_idx = (start_quad + quad) & (num_quads - 1);
        let b = quad_idx * 4;
        let w0 = words[b].load(Ordering::Relaxed);
        let w1 = words[b + 1].load(Ordering::Relaxed);
        let w2 = words[b + 2].load(Ordering::Relaxed);
        let w3 = words[b + 3].load(Ordering::Relaxed);

        let full_01 = w0 & w1;
        if (full_01 & w2 & w3) == !0u64 {
            continue;
        }
        if full_01 != !0u64 {
            return Some(if w0 != !0u64 { b } else { b + 1 });
        }
        return Some(if w2 != !0u64 { b + 2 } else { b + 3 });
    }
    None
}

#[inline]
fn scan_bitmap(words: &[AtomicU64], start: usize, word_mask: usize) -> Option<usize> {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        scan_avx2_256(words, start, word_mask)
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        scan_sse2_128(words, start, word_mask)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        scan_swar_64(words, start, word_mask)
    }
}

fn alloc_arena_pages(total_bytes: usize) -> Result<(*mut u8, Layout), RdmaError> {
    let layout = Layout::from_size_align(total_bytes, RDMA_ARENA_PAGE_SIZE)
        .map_err(|e| RdmaError::Library(format!("Invalid memory layout for RDMA arena: {e}")))?;

    // SAFETY: `layout` has non-zero page alignment and valid size.
    let ptr = unsafe { alloc_zeroed(layout) };
    if ptr.is_null() {
        return Err(RdmaError::Library(format!(
            "Failed allocating {total_bytes} bytes for RDMA arena"
        )));
    }

    for offset in (0..total_bytes).step_by(RDMA_ARENA_PAGE_SIZE) {
        // SAFETY: `offset < total_bytes` within the freshly allocated buffer.
        unsafe {
            ptr.add(offset).write_volatile(0);
        }
    }

    Ok((ptr, layout))
}

fn init_bitmap(slot_count: usize) -> (Box<[AtomicU64]>, usize) {
    let words = slot_count.div_ceil(BITS_PER_ATOMIC_WORD).max(1);
    let capacity = words.max(4).next_power_of_two();
    let mut vec = Vec::with_capacity(capacity);
    for i in 0..capacity {
        let mut init_mask = 0u64;
        let start_slot = i * BITS_PER_ATOMIC_WORD;
        for bit in 0..BITS_PER_ATOMIC_WORD {
            if start_slot + bit >= slot_count {
                init_mask |= 1u64 << bit;
            }
        }
        vec.push(AtomicU64::new(init_mask));
    }
    (vec.into_boxed_slice(), capacity - 1)
}

impl RdmaSlabArenaInner {
    fn alloc_slot(&self, class: RdmaSlabClass) -> Result<u32, RdmaError> {
        let (count, words, word_mask, hint_atom, used_atom) = match class {
            RdmaSlabClass::Standard2K => (
                self.config.standard_count,
                &self.standard_masks,
                self.standard_word_mask,
                &self.standard_hint,
                &self.standard_used,
            ),
            RdmaSlabClass::Large64K => (
                self.config.large_count,
                &self.large_masks,
                self.large_word_mask,
                &self.large_hint,
                &self.large_used,
            ),
        };

        let start = hint_atom.load(Ordering::Relaxed) & word_mask;

        // SAFETY: `start < words.len()` because `word_mask == words.len() - 1`.
        let prefetch_ptr = unsafe { words.as_ptr().add(start) as *const u8 };
        velda_core::buffer::slab::prefetch_l2_range(
            prefetch_ptr,
            std::mem::size_of_val(words).min(256),
        );

        let Some(search_start) = scan_bitmap(words, start, word_mask) else {
            return Err(RdmaError::ArenaExhausted {
                class: class.as_str(),
            });
        };

        for i in 0..words.len() {
            let word_idx = (search_start + i) & word_mask;
            let atomic_word = &words[word_idx];
            let mut current = atomic_word.load(Ordering::Acquire);

            while current != !0u64 {
                let bit = (!current).trailing_zeros();
                if bit >= BITS_PER_ATOMIC_WORD as u32 {
                    break;
                }

                let slot_idx = (word_idx * BITS_PER_ATOMIC_WORD + bit as usize) as u32;
                if slot_idx as usize >= count {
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
                        used_atom.fetch_add(1, Ordering::Relaxed);
                        hint_atom.store(word_idx, Ordering::Relaxed);
                        return Ok(slot_idx);
                    }
                    Err(actual) => current = actual,
                }
            }
        }

        Err(RdmaError::ArenaExhausted {
            class: class.as_str(),
        })
    }

    fn free_slot(&self, class: RdmaSlabClass, slot_idx: u32) {
        let (masks, used) = match class {
            RdmaSlabClass::Standard2K => (&self.standard_masks, &self.standard_used),
            RdmaSlabClass::Large64K => (&self.large_masks, &self.large_used),
        };
        let word_idx = (slot_idx as usize) / BITS_PER_ATOMIC_WORD;
        let bit = (slot_idx as usize) % BITS_PER_ATOMIC_WORD;
        if word_idx < masks.len() {
            masks[word_idx].fetch_and(!(1u64 << bit), Ordering::Release);
            used.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn pd(&self) -> Option<Arc<ProtectionDomain>> {
        self.mr.as_ref().map(|m| m.pd().clone())
    }
}

#[derive(Clone)]
pub struct RdmaSlabArena {
    inner: Arc<RdmaSlabArenaInner>,
}

impl Default for RdmaSlabArena {
    fn default() -> Self {
        Self::new_mock(RdmaSlabConfig::default())
            .expect("Failed to initialize default mock RDMA slab arena")
    }
}

impl RdmaSlabArena {
    pub fn new_mock(config: RdmaSlabConfig) -> Result<Self, RdmaError> {
        let (ptr, layout) = alloc_arena_pages(config.total_bytes())?;
        Self::create_with_ptr(ptr, layout, None, 1, config)
    }

    pub fn new_hardware(
        pd: Arc<ProtectionDomain>,
        config: RdmaSlabConfig,
    ) -> Result<Self, RdmaError> {
        let total_bytes = config.total_bytes();
        let (ptr, layout) = alloc_arena_pages(total_bytes)?;

        let mr = match MemoryRegion::register(pd, ptr, total_bytes, IBV_ACCESS_LOCAL_WRITE) {
            Ok(region) => region,
            Err(e) => {
                // SAFETY: Registration failed; `ptr`/`layout` came from `alloc_arena_pages`.
                unsafe {
                    dealloc(ptr, layout);
                }
                return Err(e);
            }
        };

        let lkey = mr.lkey();
        Self::create_with_ptr(ptr, layout, Some(mr), lkey, config)
    }

    pub fn new_auto(config: &RdmaConfig, slab_config: RdmaSlabConfig) -> Result<Self, RdmaError> {
        if config.force_mock {
            return Self::new_mock(slab_config);
        }

        if let Ok(devs) = RdmaDevice::list_all() {
            let dev = match &config.device_name {
                Some(name) => devs.into_iter().find(|d| d.name() == name),
                None => devs.into_iter().next(),
            };

            if let Some(dev) = dev
                && let Ok(ctx) = dev.open()
                && let Ok(pd) = ProtectionDomain::new(ctx)
                && let Ok(arena) = Self::new_hardware(pd, slab_config)
            {
                return Ok(arena);
            }
        }

        #[cfg(test)]
        {
            Self::new_mock(slab_config)
        }

        #[cfg(not(test))]
        Err(RdmaError::DeviceNotFound(
            "No active RDMA hardware devices detected on host for slab arena".into(),
        ))
    }

    fn create_with_ptr(
        ptr: *mut u8,
        layout: Layout,
        mr: Option<MemoryRegion>,
        lkey: u32,
        config: RdmaSlabConfig,
    ) -> Result<Self, RdmaError> {
        let (standard_masks, standard_word_mask) = init_bitmap(config.standard_count);
        let (large_masks, large_word_mask) = init_bitmap(config.large_count);

        let inner = RdmaSlabArenaInner {
            base_ptr: ptr,
            layout,
            mr,
            lkey,
            config,
            standard_masks,
            large_masks,
            standard_word_mask,
            large_word_mask,
            standard_hint: AtomicUsize::new(0),
            large_hint: AtomicUsize::new(0),
            standard_used: AtomicUsize::new(0),
            large_used: AtomicUsize::new(0),
        };

        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    pub fn acquire(&self, class: RdmaSlabClass) -> Result<RdmaSlabLease, RdmaError> {
        let slot_idx = self.inner.alloc_slot(class)?;
        let (offset, len) = match class {
            RdmaSlabClass::Standard2K => (
                (slot_idx as usize) * RdmaSlabClass::STANDARD_2K_SIZE,
                RdmaSlabClass::STANDARD_2K_SIZE,
            ),
            RdmaSlabClass::Large64K => (
                self.inner.config.large_offset()
                    + (slot_idx as usize) * RdmaSlabClass::LARGE_64K_SIZE,
                RdmaSlabClass::LARGE_64K_SIZE,
            ),
        };

        // SAFETY: `slot_idx` was atomically claimed within bounds of `base_ptr..base_ptr+total_bytes`.
        let ptr = unsafe { self.inner.base_ptr.add(offset) };
        velda_core::buffer::slab::prefetch_l3_range(ptr, 64);

        Ok(RdmaSlabLease {
            inner: Arc::clone(&self.inner),
            ptr,
            len,
            addr: ptr as u64,
            lkey: self.inner.lkey,
            class,
            slot_idx,
        })
    }

    pub fn acquire_for_size(&self, size: usize) -> Result<RdmaSlabLease, RdmaError> {
        let class = RdmaSlabClass::for_size(size).ok_or(RdmaError::BufferTooSmall {
            capacity: RdmaSlabClass::LARGE_64K_SIZE,
            needed: size,
        })?;
        self.acquire(class)
    }

    #[inline(always)]
    pub fn pd(&self) -> Option<Arc<ProtectionDomain>> {
        self.inner.pd()
    }

    #[inline]
    pub fn available_slots(&self, class: RdmaSlabClass) -> usize {
        match class {
            RdmaSlabClass::Standard2K => {
                let used = self.inner.standard_used.load(Ordering::Relaxed);
                self.inner.config.standard_count.saturating_sub(used)
            }
            RdmaSlabClass::Large64K => {
                let used = self.inner.large_used.load(Ordering::Relaxed);
                self.inner.config.large_count.saturating_sub(used)
            }
        }
    }

    #[inline(always)]
    pub fn total_slots(&self, class: RdmaSlabClass) -> usize {
        match class {
            RdmaSlabClass::Standard2K => self.inner.config.standard_count,
            RdmaSlabClass::Large64K => self.inner.config.large_count,
        }
    }

    #[inline(always)]
    pub fn lkey(&self) -> u32 {
        self.inner.lkey
    }

    #[inline(always)]
    pub fn base_addr(&self) -> u64 {
        self.inner.base_ptr as u64
    }

    #[inline(always)]
    pub fn total_bytes(&self) -> usize {
        self.inner.config.total_bytes()
    }

    #[inline(always)]
    pub fn is_hardware(&self) -> bool {
        self.inner.mr.is_some()
    }
}

pub struct RdmaSlabLease {
    inner: Arc<RdmaSlabArenaInner>,
    pub ptr: *mut u8,
    pub len: usize,
    pub addr: u64,
    pub lkey: u32,
    pub class: RdmaSlabClass,
    pub slot_idx: u32,
}

// SAFETY: `RdmaSlabLease` has exclusive access to its slot until dropped and keeps `inner` alive.
unsafe impl Send for RdmaSlabLease {}
// SAFETY: Shared references only allow immutable slice reads of the exclusively leased slot.
unsafe impl Sync for RdmaSlabLease {}

impl Deref for RdmaSlabLease {
    type Target = [u8];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl DerefMut for RdmaSlabLease {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_mut_slice()
    }
}

impl Drop for RdmaSlabLease {
    fn drop(&mut self) {
        velda_core::buffer::slab::zero_non_temporal(self.as_mut_slice());
        self.inner.free_slot(self.class, self.slot_idx);
    }
}

impl RdmaSlabLease {
    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr..ptr+len` is exclusively leased within the live arena backing allocation.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `&mut self` grants unique mutable access to the exclusively leased slot.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    #[inline(always)]
    pub fn copy_from_non_temporal(&mut self, src: &[u8]) {
        self.write_non_temporal(0, src);
    }

    #[inline]
    pub fn write_non_temporal(&mut self, offset: usize, src: &[u8]) {
        if offset >= self.len {
            return;
        }
        let to_copy = src.len().min(self.len - offset);
        if to_copy == 0 {
            return;
        }
        let dst = &mut self.as_mut_slice()[offset..offset + to_copy];
        velda_core::buffer::slab::copy_non_temporal(&src[..to_copy], dst);
    }

    #[inline(always)]
    pub fn prefetch_l3(&self, offset: usize, len: usize) {
        if offset >= self.len {
            return;
        }
        let to_prefetch = len.min(self.len - offset);
        if to_prefetch > 0 {
            // SAFETY: `offset < self.len` within the leased slot.
            velda_core::buffer::slab::prefetch_l3_range(
                unsafe { self.ptr.add(offset) },
                to_prefetch,
            );
        }
    }

    #[inline(always)]
    pub fn prefetch_nta(&self, offset: usize, len: usize) {
        if offset >= self.len {
            return;
        }
        let to_prefetch = len.min(self.len - offset);
        if to_prefetch > 0 {
            // SAFETY: `offset < self.len` within the leased slot.
            velda_core::buffer::slab::prefetch_nta_range(
                unsafe { self.ptr.add(offset) },
                to_prefetch,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_class_selection() {
        assert_eq!(
            RdmaSlabClass::for_size(1500),
            Some(RdmaSlabClass::Standard2K)
        );
        assert_eq!(
            RdmaSlabClass::for_size(2048),
            Some(RdmaSlabClass::Standard2K)
        );
        assert_eq!(RdmaSlabClass::for_size(2049), Some(RdmaSlabClass::Large64K));
        assert_eq!(
            RdmaSlabClass::for_size(65536),
            Some(RdmaSlabClass::Large64K)
        );
        assert_eq!(RdmaSlabClass::for_size(65537), None);
    }

    #[test]
    fn arena_alloc_deref() {
        let arena = RdmaSlabArena::new_mock(RdmaSlabConfig {
            standard_count: 64,
            large_count: 4,
        })
        .unwrap();

        let mut lease = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        assert_eq!(lease.len, 2048);
        assert_eq!(lease.class, RdmaSlabClass::Standard2K);
        assert_eq!(lease.slot_idx, 0);
        assert_ne!(lease.addr, 0);
        assert_eq!(lease.lkey, 1);

        lease[0] = 0xAA;
        lease[2047] = 0xBB;
        assert_eq!(lease.as_slice()[0], 0xAA);
        assert_eq!(lease.as_slice()[2047], 0xBB);

        let mut large_lease = arena.acquire(RdmaSlabClass::Large64K).unwrap();
        assert_eq!(large_lease.len, 65536);
        assert_eq!(large_lease.class, RdmaSlabClass::Large64K);
        large_lease[0] = 0x11;
        large_lease[65535] = 0x99;
        assert_eq!(large_lease[0], 0x11);
        assert_eq!(large_lease[65535], 0x99);
    }

    #[test]
    fn arena_recycle() {
        let arena = RdmaSlabArena::new_mock(RdmaSlabConfig {
            standard_count: 2,
            large_count: 1,
        })
        .unwrap();

        assert_eq!(arena.available_slots(RdmaSlabClass::Standard2K), 2);
        let lease1 = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        let lease2 = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        assert_eq!(lease1.slot_idx, 0);
        assert_eq!(lease2.slot_idx, 1);
        assert_eq!(arena.available_slots(RdmaSlabClass::Standard2K), 0);
        assert!(matches!(
            arena.acquire(RdmaSlabClass::Standard2K),
            Err(RdmaError::ArenaExhausted { .. })
        ));

        drop(lease1);
        let lease3 = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        assert_eq!(lease3.slot_idx, 0);

        drop(lease2);
        drop(lease3);
        assert_eq!(arena.available_slots(RdmaSlabClass::Standard2K), 2);
    }

    #[test]
    fn arena_acquire_for_size() {
        let arena = RdmaSlabArena::default();

        let l1 = arena.acquire_for_size(1400).unwrap();
        assert_eq!(l1.class, RdmaSlabClass::Standard2K);

        let l2 = arena.acquire_for_size(32768).unwrap();
        assert_eq!(l2.class, RdmaSlabClass::Large64K);

        assert!(matches!(
            arena.acquire_for_size(70000),
            Err(RdmaError::BufferTooSmall { .. })
        ));
    }

    #[test]
    fn arena_concurrent() {
        let arena = Arc::new(
            RdmaSlabArena::new_mock(RdmaSlabConfig {
                standard_count: 128,
                large_count: 16,
            })
            .unwrap(),
        );

        let mut handles = Vec::new();
        for _ in 0..8 {
            let arena_clone = Arc::clone(&arena);
            handles.push(std::thread::spawn(move || {
                for _ in 0..1000 {
                    let mut lease = arena_clone.acquire(RdmaSlabClass::Standard2K).unwrap();
                    lease[0] = 0x55;
                    assert_eq!(lease[0], 0x55);
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(arena.available_slots(RdmaSlabClass::Standard2K), 128);
    }

    #[test]
    fn bitmap_saturation() {
        let arena = RdmaSlabArena::new_mock(RdmaSlabConfig {
            standard_count: 512,
            large_count: 64,
        })
        .unwrap();

        let mut leases = Vec::with_capacity(512);
        for i in 0..512 {
            let lease = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
            assert_eq!(lease.slot_idx, i as u32);
            leases.push(lease);
        }
        assert!(matches!(
            arena.acquire(RdmaSlabClass::Standard2K),
            Err(RdmaError::ArenaExhausted { .. })
        ));

        leases.remove(100);
        let recycled = arena.acquire(RdmaSlabClass::Standard2K).unwrap();
        assert_eq!(recycled.slot_idx, 100);
    }

    #[test]
    fn bitmap_scan_equivalence() {
        let words = [
            AtomicU64::new(!0u64),
            AtomicU64::new(!0u64),
            AtomicU64::new(!0u64),
            AtomicU64::new(!0u64),
            AtomicU64::new(!(1u64 << 12)),
            AtomicU64::new(!0u64),
            AtomicU64::new(!0u64),
            AtomicU64::new(!0u64),
        ];

        assert_eq!(scan_swar_64(&words, 0, 7), Some(4));
        #[cfg(target_arch = "x86_64")]
        assert_eq!(scan_sse2_128(&words, 0, 7), Some(4));
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        assert_eq!(scan_avx2_256(&words, 0, 7), Some(4));

        words[4].store(!0u64, Ordering::Relaxed);

        assert_eq!(scan_swar_64(&words, 0, 7), None);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(scan_sse2_128(&words, 0, 7), None);
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        assert_eq!(scan_avx2_256(&words, 0, 7), None);
    }
}
