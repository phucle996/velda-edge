use std::alloc::Layout;
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const PAGE_SIZE: usize = 4096;
const NON_TEMPORAL_THRESHOLD: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlabClass {
    Small4K = 4096,
    Medium16K = 16384,
    Standard32K = 32768,
    Large64K = 65536,
}

impl SlabClass {
    #[inline(always)]
    pub const fn byte_size(self) -> usize {
        self as usize
    }

    #[inline(always)]
    pub const fn for_size(len: usize) -> Option<Self> {
        if len <= Self::Small4K.byte_size() {
            Some(Self::Small4K)
        } else if len <= Self::Medium16K.byte_size() {
            Some(Self::Medium16K)
        } else if len <= Self::Standard32K.byte_size() {
            Some(Self::Standard32K)
        } else if len <= Self::Large64K.byte_size() {
            Some(Self::Large64K)
        } else {
            None
        }
    }
}

pub const HUGE_PAGE_SIZE: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaBackingKind {
    HugePages,
    ContiguousMmap,
    Heap,
}

#[derive(Debug)]
enum ArenaBacking {
    MmapHuge { len: usize },
    MmapStandard { len: usize },
    Heap(Layout),
}

pub struct ContiguousArena {
    ptr: NonNull<u8>,
    backing: ArenaBacking,
    total_bytes: usize,
}

// SAFETY: `ContiguousArena` owns an immutable base mapping whose disjoint sub-slices are handed
// out exclusively to `PayloadSlab` instances while an `Arc<ContiguousArena>` keeps it alive.
unsafe impl Send for ContiguousArena {}
// SAFETY: Shared references to `ContiguousArena` only expose metadata; disjoint slab ownership
// prevents aliasing across threads.
unsafe impl Sync for ContiguousArena {}

impl ContiguousArena {
    pub fn new(total_bytes: usize) -> Self {
        if total_bytes == 0 {
            return Self {
                ptr: NonNull::dangling(),
                backing: ArenaBacking::Heap(Layout::from_size_align(0, PAGE_SIZE).unwrap()),
                total_bytes: 0,
            };
        }

        let huge_bytes = (total_bytes + HUGE_PAGE_SIZE - 1) & !(HUGE_PAGE_SIZE - 1);

        #[cfg(target_os = "linux")]
        {
            const MAP_HUGE_2MB: libc::c_int = 21 << 26;
            let mmap_flags =
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_HUGETLB | MAP_HUGE_2MB;
            // SAFETY: Anonymous private mmap with valid length `huge_bytes > 0` and fd `-1`.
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
                // SAFETY: Checked `ptr` is non-null and not `MAP_FAILED`.
                let non_null = unsafe { NonNull::new_unchecked(ptr as *mut u8) };
                Self::eager_prewarm(non_null.as_ptr(), total_bytes);
                return Self {
                    ptr: non_null,
                    backing: ArenaBacking::MmapHuge { len: huge_bytes },
                    total_bytes,
                };
            }

            let std_flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            // SAFETY: Anonymous private mmap with valid length `huge_bytes > 0` and fd `-1`.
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
                // SAFETY: Checked `ptr` is non-null and not `MAP_FAILED`.
                let non_null = unsafe { NonNull::new_unchecked(ptr as *mut u8) };
                Self::eager_prewarm(non_null.as_ptr(), total_bytes);
                return Self {
                    ptr: non_null,
                    backing: ArenaBacking::MmapStandard { len: huge_bytes },
                    total_bytes,
                };
            }
        }

        let layout = Layout::from_size_align(total_bytes, PAGE_SIZE)
            .expect("invalid memory layout for contiguous baseline arena");
        // SAFETY: `total_bytes > 0` and `PAGE_SIZE` is a valid power-of-two alignment.
        let raw_ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        let ptr = match NonNull::new(raw_ptr) {
            Some(p) => p,
            None => std::alloc::handle_alloc_error(layout),
        };

        Self::eager_prewarm(raw_ptr, total_bytes);

        Self {
            ptr,
            backing: ArenaBacking::Heap(layout),
            total_bytes,
        }
    }

    #[inline(always)]
    fn eager_prewarm(raw_ptr: *mut u8, total_bytes: usize) {
        let mut page_offset = 0;
        while page_offset < total_bytes {
            // SAFETY: `page_offset < total_bytes` is within the freshly allocated writable region.
            unsafe {
                std::ptr::write_volatile(raw_ptr.add(page_offset), 0);
            }
            page_offset += PAGE_SIZE;
        }
    }

    #[inline(always)]
    pub fn backing_kind(&self) -> ArenaBackingKind {
        match self.backing {
            ArenaBacking::MmapHuge { .. } => ArenaBackingKind::HugePages,
            ArenaBacking::MmapStandard { .. } => ArenaBackingKind::ContiguousMmap,
            ArenaBacking::Heap(_) => ArenaBackingKind::Heap,
        }
    }

    #[inline(always)]
    pub fn is_huge_pages(&self) -> bool {
        matches!(self.backing, ArenaBacking::MmapHuge { .. })
    }

    #[inline(always)]
    pub const fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const u8 {
        self.ptr.as_ptr()
    }

    #[inline(always)]
    pub fn as_mut_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }
}

impl Drop for ContiguousArena {
    fn drop(&mut self) {
        match self.backing {
            ArenaBacking::MmapHuge { len } | ArenaBacking::MmapStandard { len } => {
                #[cfg(target_os = "linux")]
                // SAFETY: `self.ptr` and `len` came from a successful `libc::mmap` in `Self::new`
                // and no slab remains alive because every slab holds an `Arc<ContiguousArena>`.
                unsafe {
                    libc::munmap(self.ptr.as_ptr() as *mut libc::c_void, len);
                }
            }
            ArenaBacking::Heap(layout) => {
                if layout.size() > 0 {
                    // SAFETY: `self.ptr` was allocated with `alloc_zeroed(layout)` in `Self::new`.
                    unsafe {
                        std::alloc::dealloc(self.ptr.as_ptr(), layout);
                    }
                }
            }
        }
    }
}

enum SlabStorage {
    Arena {
        ptr: NonNull<u8>,
        _arena: Arc<ContiguousArena>,
    },
    Dynamic(Box<[u8]>),
}

pub struct PayloadSlab {
    storage: SlabStorage,
    class: SlabClass,
}

// SAFETY: Each `PayloadSlab` owns a unique, non-aliasing byte range (either a `Box<[u8]>` or an
// exclusive slice of a `ContiguousArena` kept alive by `_arena`).
unsafe impl Send for PayloadSlab {}
// SAFETY: Shared references only allow immutable slice reads of the owned byte range.
unsafe impl Sync for PayloadSlab {}

impl std::fmt::Debug for PayloadSlab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayloadSlab")
            .field("class", &self.class)
            .field("is_arena", &self.is_arena())
            .field("len", &self.len())
            .finish()
    }
}

impl PayloadSlab {
    pub fn new(class: SlabClass) -> Self {
        let size = class.byte_size();
        let mut buf = vec![0u8; size].into_boxed_slice();
        ContiguousArena::eager_prewarm(buf.as_mut_ptr(), size);
        Self {
            storage: SlabStorage::Dynamic(buf),
            class,
        }
    }

    pub(crate) unsafe fn from_arena(
        arena: Arc<ContiguousArena>,
        ptr: NonNull<u8>,
        class: SlabClass,
    ) -> Self {
        Self {
            storage: SlabStorage::Arena { ptr, _arena: arena },
            class,
        }
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        match &self.storage {
            // SAFETY: `ptr` points to an initialized exclusive `class.byte_size()` slice inside `_arena`.
            SlabStorage::Arena { ptr, .. } => unsafe {
                std::slice::from_raw_parts(ptr.as_ptr(), self.class.byte_size())
            },
            SlabStorage::Dynamic(buf) => buf.as_ref(),
        }
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        match &mut self.storage {
            // SAFETY: Unique `&mut self` access to an exclusive `class.byte_size()` slice inside `_arena`.
            SlabStorage::Arena { ptr, .. } => unsafe {
                std::slice::from_raw_parts_mut(ptr.as_ptr(), self.class.byte_size())
            },
            SlabStorage::Dynamic(buf) => buf.as_mut(),
        }
    }

    #[inline(always)]
    pub const fn class(&self) -> SlabClass {
        self.class
    }

    #[inline(always)]
    pub const fn len(&self) -> usize {
        self.class.byte_size()
    }

    #[inline(always)]
    pub const fn is_empty(&self) -> bool {
        false
    }

    #[inline(always)]
    pub fn is_arena(&self) -> bool {
        matches!(self.storage, SlabStorage::Arena { .. })
    }

    #[inline(always)]
    pub fn is_dynamic(&self) -> bool {
        matches!(self.storage, SlabStorage::Dynamic(_))
    }

    #[inline(always)]
    pub fn as_ptr(&self) -> *const u8 {
        match &self.storage {
            SlabStorage::Arena { ptr, .. } => ptr.as_ptr(),
            SlabStorage::Dynamic(buf) => buf.as_ptr(),
        }
    }

    #[inline(always)]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        match &mut self.storage {
            SlabStorage::Arena { ptr, .. } => ptr.as_ptr(),
            SlabStorage::Dynamic(buf) => buf.as_mut_ptr(),
        }
    }

    #[inline(always)]
    pub fn copy_from_non_temporal(&mut self, src: &[u8]) {
        self.write_non_temporal(0, src);
    }

    #[inline]
    pub fn write_non_temporal(&mut self, offset: usize, src: &[u8]) {
        let total_len = self.len();
        if offset >= total_len {
            return;
        }
        let to_copy = src.len().min(total_len - offset);
        if to_copy == 0 {
            return;
        }
        let dst_slice = &mut self.as_mut_slice()[offset..offset + to_copy];
        copy_non_temporal(&src[..to_copy], dst_slice);
    }

    #[inline(always)]
    pub fn prefetch_nta(&self, offset: usize, len: usize) {
        let total_len = self.len();
        if offset >= total_len {
            return;
        }
        let to_prefetch = len.min(total_len - offset);
        if to_prefetch == 0 {
            return;
        }
        // SAFETY: `offset < total_len`, so `as_ptr().add(offset)` is within the slab allocation.
        let base_ptr = unsafe { self.as_ptr().add(offset) };
        prefetch_nta_range(base_ptr, to_prefetch);
    }

    #[inline(always)]
    pub fn prefetch_l3(&self, offset: usize, len: usize) {
        let total_len = self.len();
        if offset >= total_len {
            return;
        }
        let to_prefetch = len.min(total_len - offset);
        if to_prefetch == 0 {
            return;
        }
        // SAFETY: `offset < total_len`, so `as_ptr().add(offset)` is within the slab allocation.
        let base_ptr = unsafe { self.as_ptr().add(offset) };
        prefetch_l3_range(base_ptr, to_prefetch);
    }

    #[inline]
    pub fn zero_non_temporal(&mut self, offset: usize, len: usize) {
        let total_len = self.len();
        if offset >= total_len {
            return;
        }
        let to_zero = len.min(total_len - offset);
        if to_zero == 0 {
            return;
        }
        let dst_slice = &mut self.as_mut_slice()[offset..offset + to_zero];
        zero_non_temporal(dst_slice);
    }
}

#[inline(always)]
pub fn prefetch_l2_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_T1, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint; `wrapping_add` avoids UB on pointer arithmetic.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_T1);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl2keep, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

#[inline(always)]
pub fn prefetch_l3_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_T2, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_T2);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl3keep, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

#[inline(always)]
pub fn prefetch_nta_range(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let limit = len.min(256);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_NTA, _mm_prefetch};
        let mut i = 0;
        while i < limit {
            // SAFETY: Hardware prefetch is a non-faulting hint.
            unsafe {
                _mm_prefetch(ptr.wrapping_add(i) as *const i8, _MM_HINT_NTA);
            }
            i += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut i = 0;
        while i < limit {
            // SAFETY: `prfm` is a non-faulting hardware prefetch hint.
            unsafe {
                std::arch::asm!(
                    "prfm pldl1strm, [{0}]",
                    in(reg) ptr.wrapping_add(i),
                    options(nostack, preserves_flags, readonly)
                );
            }
            i += 64;
        }
    }
}

pub type CopyNonTemporalFn = fn(src: &[u8], dst: &mut [u8]);
pub type ZeroNonTemporalFn = fn(dst: &mut [u8]);

#[inline]
pub fn copy_non_temporal(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    if len < NON_TEMPORAL_THRESHOLD {
        dst[..len].copy_from_slice(&src[..len]);
        return;
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        #[target_feature(enable = "avx2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn stream_avx2(src: &[u8], dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (32usize.wrapping_sub(dst_addr & 31)) & 31;
            if lead > 0 {
                dst[..lead].copy_from_slice(&src[..lead]);
            }
            let stream_bytes = ((len - lead) / 32) * 32;
            let end_stream = lead + stream_bytes;
            let mut offset = lead;
            while offset < end_stream {
                // SAFETY: `offset + 32 <= len <= src.len().min(dst.len())` and `dst + offset` is 32-byte aligned.
                unsafe {
                    let v = _mm256_loadu_si256(src.as_ptr().add(offset) as *const __m256i);
                    _mm256_stream_si256(dst.as_mut_ptr().add(offset) as *mut __m256i, v);
                }
                offset += 32;
            }
            if end_stream < len {
                dst[end_stream..len].copy_from_slice(&src[end_stream..len]);
            }
            _mm_sfence();
        }
        // SAFETY: `target_feature = "avx2"` is enabled at compile time and `len <= src.len().min(dst.len())`.
        unsafe {
            stream_avx2(src, dst, len);
        }
    }

    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        #[target_feature(enable = "sse2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn stream_sse2(src: &[u8], dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (16usize.wrapping_sub(dst_addr & 15)) & 15;
            if lead > 0 {
                dst[..lead].copy_from_slice(&src[..lead]);
            }
            let stream_bytes = ((len - lead) / 16) * 16;
            let end_stream = lead + stream_bytes;
            let mut offset = lead;
            while offset < end_stream {
                // SAFETY: `offset + 16 <= len <= src.len().min(dst.len())` and `dst + offset` is 16-byte aligned.
                unsafe {
                    let v = _mm_loadu_si128(src.as_ptr().add(offset) as *const __m128i);
                    _mm_stream_si128(dst.as_mut_ptr().add(offset) as *mut __m128i, v);
                }
                offset += 16;
            }
            if end_stream < len {
                dst[end_stream..len].copy_from_slice(&src[end_stream..len]);
            }
            _mm_sfence();
        }
        // SAFETY: SSE2 is baseline on x86_64 and `len <= src.len().min(dst.len())`.
        unsafe {
            stream_sse2(src, dst, len);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut i = 0;
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len <= src.len().min(dst.len())` and reads/writes are unaligned.
            unsafe {
                let w0 = std::ptr::read_unaligned(src.as_ptr().add(i) as *const u64);
                let w1 = std::ptr::read_unaligned(src.as_ptr().add(i + 8) as *const u64);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i) as *mut u64, w0);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i + 8) as *mut u64, w1);
            }
            i += 16;
        }
        if i < len {
            dst[i..len].copy_from_slice(&src[i..len]);
        }
    }
}

pub static COPY_NON_TEMPORAL_FN: std::sync::LazyLock<CopyNonTemporalFn> =
    std::sync::LazyLock::new(|| copy_non_temporal);

#[inline]
pub fn zero_non_temporal(dst: &mut [u8]) {
    let len = dst.len();
    if len < NON_TEMPORAL_THRESHOLD {
        dst.fill(0);
        return;
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        #[target_feature(enable = "avx2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn zero_avx2(dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (32usize.wrapping_sub(dst_addr & 31)) & 31;
            if lead > 0 {
                dst[..lead].fill(0);
            }
            let stream_bytes = ((len - lead) / 32) * 32;
            let end_stream = lead + stream_bytes;
            // SAFETY: `offset + 32 <= len == dst.len()` and `dst + offset` is 32-byte aligned.
            unsafe {
                let zero = _mm256_setzero_si256();
                let mut offset = lead;
                while offset < end_stream {
                    _mm256_stream_si256(dst.as_mut_ptr().add(offset) as *mut __m256i, zero);
                    offset += 32;
                }
            }
            if end_stream < len {
                dst[end_stream..len].fill(0);
            }
            _mm_sfence();
        }
        // SAFETY: `target_feature = "avx2"` is enabled at compile time and `len == dst.len()`.
        unsafe {
            zero_avx2(dst, len);
        }
    }

    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        #[target_feature(enable = "sse2")]
        #[allow(clippy::cast_ptr_alignment)]
        unsafe fn zero_sse2(dst: &mut [u8], len: usize) {
            use std::arch::x86_64::*;
            let dst_addr = dst.as_mut_ptr() as usize;
            let lead = (16usize.wrapping_sub(dst_addr & 15)) & 15;
            if lead > 0 {
                dst[..lead].fill(0);
            }
            let stream_bytes = ((len - lead) / 16) * 16;
            let end_stream = lead + stream_bytes;
            // SAFETY: `offset + 16 <= len == dst.len()` and `dst + offset` is 16-byte aligned.
            unsafe {
                let zero = _mm_setzero_si128();
                let mut offset = lead;
                while offset < end_stream {
                    _mm_stream_si128(dst.as_mut_ptr().add(offset) as *mut __m128i, zero);
                    offset += 16;
                }
            }
            if end_stream < len {
                dst[end_stream..len].fill(0);
            }
            _mm_sfence();
        }
        // SAFETY: SSE2 is baseline on x86_64 and `len == dst.len()`.
        unsafe {
            zero_sse2(dst, len);
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut i = 0;
        while i + 16 <= len {
            // SAFETY: `i + 16 <= len == dst.len()` and writes are unaligned.
            unsafe {
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i) as *mut u64, 0);
                std::ptr::write_unaligned(dst.as_mut_ptr().add(i + 8) as *mut u64, 0);
            }
            i += 16;
        }
        if i < len {
            dst[i..len].fill(0);
        }
    }
}

pub static ZERO_NON_TEMPORAL_FN: std::sync::LazyLock<ZeroNonTemporalFn> =
    std::sync::LazyLock::new(|| zero_non_temporal);

struct SlabBucket {
    baseline: Vec<PayloadSlab>,
    burst: VecDeque<(u64, PayloadSlab)>,
    baseline_limit: usize,
    max_burst_limit: usize,
}

fn evict_expired_burst(bucket: &mut SlabBucket, now_sec: u64, idle_ttl_secs: u64) -> usize {
    let mut evicted = 0;
    while let Some((returned_at_sec, _)) = bucket.burst.front() {
        if now_sec.saturating_sub(*returned_at_sec) < idle_ttl_secs {
            break;
        }
        if bucket.burst.pop_front().is_some() {
            evicted += 1;
        }
    }
    evicted
}

pub struct PayloadSlabPool {
    arena: Arc<ContiguousArena>,
    small_bucket: Mutex<SlabBucket>,
    medium_bucket: Mutex<SlabBucket>,
    standard_bucket: Mutex<SlabBucket>,
    large_bucket: Mutex<SlabBucket>,
    active_small: AtomicUsize,
    active_medium: AtomicUsize,
    active_standard: AtomicUsize,
    active_large: AtomicUsize,
    idle_ttl_secs: u64,
}

impl std::fmt::Debug for PayloadSlabPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayloadSlabPool")
            .field("arena_total_bytes", &self.arena.total_bytes())
            .field("active_small", &self.active_small.load(Ordering::Relaxed))
            .field("active_medium", &self.active_medium.load(Ordering::Relaxed))
            .field(
                "active_standard",
                &self.active_standard.load(Ordering::Relaxed),
            )
            .field("active_large", &self.active_large.load(Ordering::Relaxed))
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveSlabLimits {
    pub small_baseline: usize,
    pub small_max_cap: usize,
    pub medium_baseline: usize,
    pub medium_max_cap: usize,
    pub standard_baseline: usize,
    pub standard_max_cap: usize,
    pub large_baseline: usize,
    pub large_max_cap: usize,
    pub idle_ttl_secs: u64,
}

impl PayloadSlabPool {
    pub fn new(
        small_baseline: usize,
        medium_baseline: usize,
        standard_baseline: usize,
        large_baseline: usize,
    ) -> Arc<Self> {
        Self::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline,
            small_max_cap: small_baseline.saturating_mul(3).max(small_baseline + 16),
            medium_baseline,
            medium_max_cap: medium_baseline.saturating_mul(3).max(medium_baseline + 8),
            standard_baseline,
            standard_max_cap: standard_baseline
                .saturating_mul(3)
                .max(standard_baseline + 8),
            large_baseline,
            large_max_cap: large_baseline.saturating_mul(3).max(large_baseline + 4),
            idle_ttl_secs: 15,
        })
    }

    pub fn with_adaptive_limits(limits: AdaptiveSlabLimits) -> Arc<Self> {
        let total_arena_bytes = limits
            .small_baseline
            .saturating_mul(SlabClass::Small4K.byte_size())
            .saturating_add(
                limits
                    .medium_baseline
                    .saturating_mul(SlabClass::Medium16K.byte_size()),
            )
            .saturating_add(
                limits
                    .standard_baseline
                    .saturating_mul(SlabClass::Standard32K.byte_size()),
            )
            .saturating_add(
                limits
                    .large_baseline
                    .saturating_mul(SlabClass::Large64K.byte_size()),
            );

        let arena = Arc::new(ContiguousArena::new(total_arena_bytes));
        let base_ptr = arena.as_mut_ptr();
        let mut current_offset = 0;

        let mut carve = |count: usize, class: SlabClass| -> Vec<PayloadSlab> {
            let size = class.byte_size();
            let mut vec = Vec::with_capacity(count);
            for _ in 0..count {
                // SAFETY: `current_offset + size <= total_arena_bytes`; each slab receives a
                // non-overlapping, non-null sub-slice of `arena`.
                let slab = unsafe {
                    let slab_ptr = NonNull::new_unchecked(base_ptr.add(current_offset));
                    PayloadSlab::from_arena(Arc::clone(&arena), slab_ptr, class)
                };
                vec.push(slab);
                current_offset += size;
            }
            vec
        };

        let small_vec = carve(limits.small_baseline, SlabClass::Small4K);
        let medium_vec = carve(limits.medium_baseline, SlabClass::Medium16K);
        let standard_vec = carve(limits.standard_baseline, SlabClass::Standard32K);
        let large_vec = carve(limits.large_baseline, SlabClass::Large64K);

        debug_assert_eq!(current_offset, total_arena_bytes);

        Arc::new(Self {
            arena,
            small_bucket: Mutex::new(SlabBucket {
                baseline: small_vec,
                burst: VecDeque::new(),
                baseline_limit: limits.small_baseline,
                max_burst_limit: limits.small_max_cap.max(limits.small_baseline),
            }),
            medium_bucket: Mutex::new(SlabBucket {
                baseline: medium_vec,
                burst: VecDeque::new(),
                baseline_limit: limits.medium_baseline,
                max_burst_limit: limits.medium_max_cap.max(limits.medium_baseline),
            }),
            standard_bucket: Mutex::new(SlabBucket {
                baseline: standard_vec,
                burst: VecDeque::new(),
                baseline_limit: limits.standard_baseline,
                max_burst_limit: limits.standard_max_cap.max(limits.standard_baseline),
            }),
            large_bucket: Mutex::new(SlabBucket {
                baseline: large_vec,
                burst: VecDeque::new(),
                baseline_limit: limits.large_baseline,
                max_burst_limit: limits.large_max_cap.max(limits.large_baseline),
            }),
            active_small: AtomicUsize::new(0),
            active_medium: AtomicUsize::new(0),
            active_standard: AtomicUsize::new(0),
            active_large: AtomicUsize::new(0),
            idle_ttl_secs: limits.idle_ttl_secs,
        })
    }

    #[inline(always)]
    pub fn arena_total_bytes(&self) -> usize {
        self.arena.total_bytes()
    }

    #[inline(always)]
    pub fn arena_ptr(&self) -> *const u8 {
        self.arena.as_ptr()
    }

    #[inline(always)]
    fn bucket_and_counter(&self, class: SlabClass) -> (&Mutex<SlabBucket>, &AtomicUsize) {
        match class {
            SlabClass::Small4K => (&self.small_bucket, &self.active_small),
            SlabClass::Medium16K => (&self.medium_bucket, &self.active_medium),
            SlabClass::Standard32K => (&self.standard_bucket, &self.active_standard),
            SlabClass::Large64K => (&self.large_bucket, &self.active_large),
        }
    }

    pub fn acquire(self: &Arc<Self>, class: SlabClass) -> Option<PayloadSlabLease> {
        let (bucket_mutex, active_counter) = self.bucket_and_counter(class);
        let mut guard = bucket_mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let slab = if let Some(slab) = guard.baseline.pop() {
            if let Some(next_desc) = guard.baseline.last() {
                prefetch_l2_range(
                    next_desc as *const PayloadSlab as *const u8,
                    std::mem::size_of::<PayloadSlab>(),
                );
            }
            slab
        } else if let Some((_, slab)) = guard.burst.pop_back() {
            if let Some((_, next_desc)) = guard.burst.back() {
                prefetch_l2_range(
                    next_desc as *const PayloadSlab as *const u8,
                    std::mem::size_of::<PayloadSlab>(),
                );
            }
            slab
        } else {
            if active_counter.load(Ordering::Relaxed) >= guard.max_burst_limit {
                return None;
            }
            PayloadSlab::new(class)
        };

        active_counter.fetch_add(1, Ordering::Relaxed);

        Some(PayloadSlabLease {
            slab: Some(slab),
            pool: Arc::clone(self),
        })
    }

    #[inline(always)]
    pub fn acquire_for_size(self: &Arc<Self>, size: usize) -> Option<PayloadSlabLease> {
        let class = SlabClass::for_size(size)?;
        self.acquire(class)
    }

    #[inline(always)]
    pub fn active_leases(&self, class: SlabClass) -> usize {
        self.bucket_and_counter(class).1.load(Ordering::Relaxed)
    }

    #[inline(always)]
    pub fn baseline_slots(&self, class: SlabClass) -> usize {
        self.bucket_and_counter(class)
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .baseline_limit
    }

    #[inline(always)]
    pub fn max_burst_cap(&self, class: SlabClass) -> usize {
        self.bucket_and_counter(class)
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .max_burst_limit
    }

    #[inline(always)]
    pub fn burst_standby_count(&self, class: SlabClass) -> usize {
        self.bucket_and_counter(class)
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .burst
            .len()
    }

    #[inline(always)]
    pub fn total_pooled(&self, class: SlabClass) -> usize {
        let guard = self
            .bucket_and_counter(class)
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.baseline.len() + guard.burst.len()
    }

    #[inline(always)]
    pub fn maintain(&self) -> (usize, usize) {
        let now_sec = crate::clock::coarse_sec();
        let mut evicted = 0;
        let mut replenished = 0;

        for class in [
            SlabClass::Small4K,
            SlabClass::Medium16K,
            SlabClass::Standard32K,
            SlabClass::Large64K,
        ] {
            let (bucket_mutex, active_counter) = self.bucket_and_counter(class);
            let Ok(mut guard) = bucket_mutex.try_lock() else {
                continue;
            };

            evicted += evict_expired_burst(&mut guard, now_sec, self.idle_ttl_secs);

            let available = guard.baseline.len() + guard.burst.len();
            let low_watermark = (guard.baseline_limit / 4).max(1);
            if available > low_watermark {
                continue;
            }

            let active = active_counter.load(Ordering::Relaxed);
            let batch_size = (guard.baseline_limit / 2).max(2);
            let allowed = guard.max_burst_limit.saturating_sub(available + active);
            let to_replenish = batch_size.min(allowed);
            for _ in 0..to_replenish {
                guard.burst.push_back((now_sec, PayloadSlab::new(class)));
                replenished += 1;
            }
        }

        (evicted, replenished)
    }

    #[inline(always)]
    pub fn sweep_expired(&self) -> usize {
        let now_sec = crate::clock::coarse_sec();
        let mut evicted = 0;
        for class in [
            SlabClass::Small4K,
            SlabClass::Medium16K,
            SlabClass::Standard32K,
            SlabClass::Large64K,
        ] {
            let Ok(mut guard) = self.bucket_and_counter(class).0.try_lock() else {
                continue;
            };
            evicted += evict_expired_burst(&mut guard, now_sec, self.idle_ttl_secs);
        }
        evicted
    }

    fn recycle(&self, slab: PayloadSlab) {
        let (bucket_mutex, active_counter) = self.bucket_and_counter(slab.class);
        active_counter.fetch_sub(1, Ordering::Relaxed);

        let mut guard = bucket_mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slab.is_arena() {
            guard.baseline.push(slab);
            while guard.baseline.len() + guard.burst.len() > guard.max_burst_limit {
                if guard.burst.pop_front().is_none() {
                    break;
                }
            }
        } else if guard.baseline.len() + guard.burst.len() < guard.max_burst_limit {
            guard.burst.push_back((crate::clock::coarse_sec(), slab));
        }
    }
}

pub struct PayloadSlabLease {
    slab: Option<PayloadSlab>,
    pool: Arc<PayloadSlabPool>,
}

impl std::fmt::Debug for PayloadSlabLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PayloadSlabLease")
            .field("class", &self.class())
            .field("is_arena", &self.is_arena())
            .field("len", &self.len())
            .finish()
    }
}

impl PayloadSlabLease {
    #[inline(always)]
    pub fn class(&self) -> SlabClass {
        self.slab
            .as_ref()
            .expect("PayloadSlabLease held invalid state")
            .class()
    }

    #[inline(always)]
    pub fn is_arena(&self) -> bool {
        self.slab.as_ref().is_some_and(|s| s.is_arena())
    }

    #[inline(always)]
    pub fn is_dynamic(&self) -> bool {
        self.slab.as_ref().is_some_and(|s| s.is_dynamic())
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[u8] {
        self.deref()
    }

    #[inline(always)]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        self.deref_mut()
    }

    #[inline(always)]
    pub fn copy_from_non_temporal(&mut self, src: &[u8]) {
        self.slab
            .as_mut()
            .expect("PayloadSlabLease held invalid state")
            .copy_from_non_temporal(src);
    }

    #[inline(always)]
    pub fn write_non_temporal(&mut self, offset: usize, src: &[u8]) {
        self.slab
            .as_mut()
            .expect("PayloadSlabLease held invalid state")
            .write_non_temporal(offset, src);
    }

    #[inline(always)]
    pub fn zero_non_temporal(&mut self, offset: usize, len: usize) {
        self.slab
            .as_mut()
            .expect("PayloadSlabLease held invalid state")
            .zero_non_temporal(offset, len);
    }

    #[inline(always)]
    pub fn prefetch_nta(&self, offset: usize, len: usize) {
        self.slab
            .as_ref()
            .expect("PayloadSlabLease held invalid state")
            .prefetch_nta(offset, len);
    }

    #[inline(always)]
    pub fn prefetch_l3(&self, offset: usize, len: usize) {
        self.slab
            .as_ref()
            .expect("PayloadSlabLease held invalid state")
            .prefetch_l3(offset, len);
    }
}

impl Deref for PayloadSlabLease {
    type Target = [u8];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.slab
            .as_ref()
            .expect("PayloadSlabLease held invalid state")
            .as_slice()
    }
}

impl DerefMut for PayloadSlabLease {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.slab
            .as_mut()
            .expect("PayloadSlabLease held invalid state")
            .as_mut_slice()
    }
}

impl Drop for PayloadSlabLease {
    fn drop(&mut self) {
        if let Some(slab) = self.slab.take() {
            self.pool.recycle(slab);
        }
    }
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<PayloadSlab>;
    let _ = assert_send_sync::<PayloadSlabLease>;
    let _ = assert_send_sync::<PayloadSlabPool>;
    let _ = assert_send_sync::<ContiguousArena>;
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_sizes() {
        let small = PayloadSlab::new(SlabClass::Small4K);
        assert_eq!(small.len(), 4096);
        assert_eq!(small.class(), SlabClass::Small4K);
        assert!(small.is_dynamic());
        assert!(!small.is_arena());

        assert_eq!(PayloadSlab::new(SlabClass::Medium16K).len(), 16384);
        assert_eq!(PayloadSlab::new(SlabClass::Standard32K).len(), 32768);
        assert_eq!(PayloadSlab::new(SlabClass::Large64K).len(), 65536);
    }

    #[test]
    fn slab_class_for_size() {
        assert_eq!(SlabClass::for_size(100), Some(SlabClass::Small4K));
        assert_eq!(SlabClass::for_size(4096), Some(SlabClass::Small4K));
        assert_eq!(SlabClass::for_size(4097), Some(SlabClass::Medium16K));
        assert_eq!(SlabClass::for_size(16384), Some(SlabClass::Medium16K));
        assert_eq!(SlabClass::for_size(18 * 1024), Some(SlabClass::Standard32K));
        assert_eq!(SlabClass::for_size(32768), Some(SlabClass::Standard32K));
        assert_eq!(SlabClass::for_size(32769), Some(SlabClass::Large64K));
        assert_eq!(SlabClass::for_size(65536), Some(SlabClass::Large64K));
        assert_eq!(SlabClass::for_size(65537), None);
    }

    #[test]
    fn acquire_and_recycle() {
        let pool = PayloadSlabPool::new(2, 2, 2, 2);
        assert_eq!(pool.baseline_slots(SlabClass::Small4K), 2);
        assert_eq!(pool.active_leases(SlabClass::Small4K), 0);

        {
            let mut lease = pool.acquire(SlabClass::Small4K).unwrap();
            assert_eq!(pool.active_leases(SlabClass::Small4K), 1);
            assert_eq!(lease.len(), 4096);
            assert!(lease.is_arena());
            assert!(!lease.is_dynamic());

            lease[0] = 0xAA;
            lease[4095] = 0xBB;
            assert_eq!(lease[0], 0xAA);
            assert_eq!(lease[4095], 0xBB);
        }

        assert_eq!(pool.active_leases(SlabClass::Small4K), 0);
        let lease2 = pool.acquire(SlabClass::Small4K).unwrap();
        assert_eq!(pool.active_leases(SlabClass::Small4K), 1);
        assert!(lease2.is_arena());
    }

    #[test]
    fn burst_spillover_and_ttl() {
        crate::clock::init_clock();
        let pool = PayloadSlabPool::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline: 2,
            small_max_cap: 5,
            medium_baseline: 2,
            medium_max_cap: 4,
            standard_baseline: 1,
            standard_max_cap: 3,
            large_baseline: 1,
            large_max_cap: 3,
            idle_ttl_secs: 15,
        });
        assert_eq!(pool.baseline_slots(SlabClass::Medium16K), 2);
        assert_eq!(pool.max_burst_cap(SlabClass::Medium16K), 4);

        let l1 = pool.acquire(SlabClass::Medium16K).unwrap();
        let l2 = pool.acquire(SlabClass::Medium16K).unwrap();
        assert!(l1.is_arena());
        assert!(l2.is_arena());

        let l3 = pool.acquire(SlabClass::Medium16K).unwrap();
        let l4 = pool.acquire(SlabClass::Medium16K).unwrap();
        assert!(l3.is_dynamic());
        assert!(l4.is_dynamic());
        assert_eq!(pool.active_leases(SlabClass::Medium16K), 4);
        assert!(pool.acquire(SlabClass::Medium16K).is_none());

        drop((l3, l4));
        assert_eq!(pool.burst_standby_count(SlabClass::Medium16K), 2);
        assert_eq!(pool.sweep_expired(), 0);

        {
            let mut guard = pool.medium_bucket.lock().unwrap();
            for (ts, _) in guard.burst.iter_mut() {
                *ts = ts.saturating_sub(20);
            }
        }
        assert_eq!(pool.sweep_expired(), 2);
        assert_eq!(pool.burst_standby_count(SlabClass::Medium16K), 0);

        drop((l1, l2));
        assert_eq!(pool.active_leases(SlabClass::Medium16K), 0);
        assert_eq!(pool.total_pooled(SlabClass::Medium16K), 2);
        assert!(pool.acquire(SlabClass::Medium16K).unwrap().is_arena());
    }

    #[test]
    fn maintain_replenish_and_decay() {
        crate::clock::init_clock();
        let pool = PayloadSlabPool::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline: 4,
            small_max_cap: 12,
            medium_baseline: 4,
            medium_max_cap: 12,
            standard_baseline: 4,
            standard_max_cap: 12,
            large_baseline: 4,
            large_max_cap: 12,
            idle_ttl_secs: 15,
        });

        let leases: Vec<_> = (0..4)
            .map(|_| pool.acquire(SlabClass::Standard32K).unwrap())
            .collect();
        assert_eq!(pool.total_pooled(SlabClass::Standard32K), 0);

        let (evicted, replenished) = pool.maintain();
        assert_eq!(evicted, 0);
        assert!(replenished > 0);
        assert!(pool.burst_standby_count(SlabClass::Standard32K) >= 2);

        let l5 = pool.acquire(SlabClass::Standard32K).unwrap();
        assert_eq!(l5.len(), 32768);
        assert!(l5.is_dynamic());

        drop((leases, l5));

        {
            let mut guard = pool.standard_bucket.lock().unwrap();
            for (ts, _) in guard.burst.iter_mut() {
                *ts = ts.saturating_sub(20);
            }
        }
        let (evicted_after, _) = pool.maintain();
        assert!(evicted_after > 0);
        assert_eq!(pool.burst_standby_count(SlabClass::Standard32K), 0);
    }

    #[test]
    fn contiguous_arena_slicing() {
        let limits = AdaptiveSlabLimits {
            small_baseline: 4,
            small_max_cap: 8,
            medium_baseline: 2,
            medium_max_cap: 4,
            standard_baseline: 2,
            standard_max_cap: 4,
            large_baseline: 1,
            large_max_cap: 2,
            idle_ttl_secs: 15,
        };
        let expected_total_bytes = 4 * 4096 + 2 * 16384 + 2 * 32768 + 65536;
        let pool = PayloadSlabPool::with_adaptive_limits(limits);
        assert_eq!(pool.arena_total_bytes(), expected_total_bytes);

        let arena_start = pool.arena_ptr() as usize;
        let arena_end = arena_start + expected_total_bytes;
        assert_eq!(arena_start % PAGE_SIZE, 0);

        let mut leases = Vec::new();
        for _ in 0..4 {
            leases.push(pool.acquire(SlabClass::Small4K).unwrap());
        }
        for _ in 0..2 {
            leases.push(pool.acquire(SlabClass::Medium16K).unwrap());
        }
        for _ in 0..2 {
            leases.push(pool.acquire(SlabClass::Standard32K).unwrap());
        }
        leases.push(pool.acquire(SlabClass::Large64K).unwrap());

        let mut ranges: Vec<(usize, usize)> = leases
            .iter()
            .map(|l| (l.as_ptr() as usize, l.as_ptr() as usize + l.len()))
            .collect();
        ranges.sort_by_key(|r| r.0);

        assert_eq!(ranges[0].0, arena_start);
        for &(start, _) in &ranges {
            assert_eq!(start % PAGE_SIZE, 0);
        }
        for w in ranges.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
        assert_eq!(ranges.last().unwrap().1, arena_end);

        for (idx, lease) in leases.iter_mut().enumerate() {
            let fill = (idx as u8) + 1;
            let last = lease.len() - 1;
            lease[0] = fill;
            lease[last] = 0xAA ^ fill;
        }
        for (idx, lease) in leases.iter().enumerate() {
            let fill = (idx as u8) + 1;
            assert_eq!(lease[0], fill);
            assert_eq!(lease[lease.len() - 1], 0xAA ^ fill);
        }

        drop(leases);
        assert_eq!(pool.total_pooled(SlabClass::Small4K), 4);
        assert_eq!(pool.total_pooled(SlabClass::Medium16K), 2);
        assert_eq!(pool.total_pooled(SlabClass::Standard32K), 2);
        assert_eq!(pool.total_pooled(SlabClass::Large64K), 1);
    }

    #[test]
    fn lease_lifecycle() {
        let pool = PayloadSlabPool::new(1, 1, 1, 1);
        for class in [
            SlabClass::Small4K,
            SlabClass::Medium16K,
            SlabClass::Standard32K,
            SlabClass::Large64K,
        ] {
            let mut lease = pool.acquire(class).unwrap();
            assert_eq!(lease.class(), class);
            assert_eq!(lease.len(), class.byte_size());
            assert!(!lease.is_empty());

            let last_idx = lease.len() - 1;
            lease[0] = 0x12;
            lease[last_idx] = 0x34;
            lease.as_mut_slice()[1] = 0x56;
            assert_eq!(lease[0], 0x12);
            assert_eq!(lease.as_slice()[1], 0x56);
            assert_eq!(lease[last_idx], 0x34);

            drop(lease);
            assert_eq!(pool.active_leases(class), 0);
        }
    }

    #[test]
    fn multithreaded_acquire() {
        let pool = PayloadSlabPool::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline: 8,
            small_max_cap: 32,
            medium_baseline: 8,
            medium_max_cap: 32,
            standard_baseline: 4,
            standard_max_cap: 16,
            large_baseline: 4,
            large_max_cap: 16,
            idle_ttl_secs: 15,
        });

        let handles: Vec<_> = (0..8)
            .map(|tid| {
                let pool_clone = Arc::clone(&pool);
                std::thread::spawn(move || {
                    for i in 0..100 {
                        let class = match (tid + i) % 4 {
                            0 => SlabClass::Small4K,
                            1 => SlabClass::Medium16K,
                            2 => SlabClass::Standard32K,
                            _ => SlabClass::Large64K,
                        };
                        let mut lease = pool_clone.acquire(class).unwrap();
                        let val = ((tid * 17 + i) % 251 + 1) as u8;
                        let last = lease.len() - 1;
                        lease[0] = val;
                        lease[last] = val ^ 0xFF;
                        assert_eq!(lease[0], val);
                        assert_eq!(lease[last], val ^ 0xFF);
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        assert_eq!(pool.active_leases(SlabClass::Small4K), 0);
        assert_eq!(pool.active_leases(SlabClass::Medium16K), 0);
        assert_eq!(pool.active_leases(SlabClass::Standard32K), 0);
        assert_eq!(pool.active_leases(SlabClass::Large64K), 0);
    }

    #[test]
    fn zero_baseline_pool() {
        let pool = PayloadSlabPool::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline: 0,
            small_max_cap: 4,
            medium_baseline: 0,
            medium_max_cap: 4,
            standard_baseline: 0,
            standard_max_cap: 4,
            large_baseline: 0,
            large_max_cap: 4,
            idle_ttl_secs: 15,
        });
        assert_eq!(pool.arena_total_bytes(), 0);

        let lease = pool.acquire(SlabClass::Small4K).unwrap();
        assert!(lease.is_dynamic());
        assert!(!lease.is_arena());
        drop(lease);
        assert_eq!(pool.burst_standby_count(SlabClass::Small4K), 1);
    }

    #[test]
    fn non_temporal_copy_zero() {
        let src: Vec<u8> = (0..4137).map(|i| ((i * 31 + 17) & 0xFF) as u8).collect();
        for &offset in &[0usize, 1, 3, 7, 15, 31] {
            let mut dst = vec![0xEEu8; src.len() + 64];
            copy_non_temporal(&src, &mut dst[offset..offset + src.len()]);
            assert_eq!(&dst[offset..offset + src.len()], &src[..]);
            assert!(dst[..offset].iter().all(|&b| b == 0xEE));
            assert!(dst[offset + src.len()..].iter().all(|&b| b == 0xEE));

            zero_non_temporal(&mut dst[offset..offset + src.len()]);
            assert!(dst[offset..offset + src.len()].iter().all(|&b| b == 0));
            assert!(dst[..offset].iter().all(|&b| b == 0xEE));
            assert!(dst[offset + src.len()..].iter().all(|&b| b == 0xEE));
        }

        let pool = PayloadSlabPool::new(1, 1, 1, 1);
        let mut lease = pool.acquire(SlabClass::Small4K).unwrap();
        lease.copy_from_non_temporal(&src[..4096]);
        lease.prefetch_nta(0, 4096);
        lease.prefetch_l3(0, 4096);
        assert_eq!(&lease[..4096], &src[..4096]);
        lease.zero_non_temporal(0, 4096);
        assert!(lease.iter().all(|&b| b == 0));
    }

    #[test]
    fn lifo_burst_reuse() {
        let pool = PayloadSlabPool::with_adaptive_limits(AdaptiveSlabLimits {
            small_baseline: 1,
            small_max_cap: 4,
            medium_baseline: 1,
            medium_max_cap: 4,
            standard_baseline: 1,
            standard_max_cap: 4,
            large_baseline: 1,
            large_max_cap: 4,
            idle_ttl_secs: 15,
        });

        let base = pool.acquire(SlabClass::Small4K).unwrap();
        let b1 = pool.acquire(SlabClass::Small4K).unwrap();
        let b2 = pool.acquire(SlabClass::Small4K).unwrap();
        let b1_ptr = b1.as_ptr() as usize;
        let b2_ptr = b2.as_ptr() as usize;

        drop(b1);
        drop(b2);
        assert_eq!(pool.burst_standby_count(SlabClass::Small4K), 2);

        let reacquired = pool.acquire(SlabClass::Small4K).unwrap();
        assert_eq!(reacquired.as_ptr() as usize, b2_ptr);
        assert_ne!(reacquired.as_ptr() as usize, b1_ptr);
        drop((reacquired, base));
    }

    #[test]
    fn contiguous_arena_alloc() {
        let zero_arena = ContiguousArena::new(0);
        assert_eq!(zero_arena.total_bytes(), 0);
        assert_eq!(zero_arena.backing_kind(), ArenaBackingKind::Heap);

        let arena_2mb = ContiguousArena::new(HUGE_PAGE_SIZE);
        assert_eq!(arena_2mb.total_bytes(), HUGE_PAGE_SIZE);
        assert!(!arena_2mb.as_ptr().is_null());
        assert!(matches!(
            arena_2mb.backing_kind(),
            ArenaBackingKind::HugePages | ArenaBackingKind::ContiguousMmap | ArenaBackingKind::Heap
        ));

        // SAFETY: `arena_2mb` owns `HUGE_PAGE_SIZE` writable bytes and is exclusively accessed here.
        unsafe {
            let ptr = arena_2mb.as_mut_ptr();
            std::ptr::write_volatile(ptr, 0xAA);
            std::ptr::write_volatile(ptr.add(HUGE_PAGE_SIZE - 1), 0x55);
            assert_eq!(std::ptr::read_volatile(ptr), 0xAA);
            assert_eq!(std::ptr::read_volatile(ptr.add(HUGE_PAGE_SIZE - 1)), 0x55);
        }
    }
}
