use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::page::ArenaRegion;

pub const PAGE_SIZE: usize = 4096;
pub const HUGE_PAGE_SIZE: usize = 2 * 1024 * 1024;
pub const GIGANTIC_PAGE_SIZE: usize = 1024 * 1024 * 1024;
pub const PAGES_PER_HUGE_PAGE: usize = HUGE_PAGE_SIZE / PAGE_SIZE;

#[cfg(target_pointer_width = "64")]
pub const MAX_ARENA_BYTES: usize = (u32::MAX as usize / PAGES_PER_HUGE_PAGE) * HUGE_PAGE_SIZE;
#[cfg(not(target_pointer_width = "64"))]
pub const MAX_ARENA_BYTES: usize = ((isize::MAX as usize / 2) / HUGE_PAGE_SIZE) * HUGE_PAGE_SIZE;

const SHRINK_IDLE_SECS: u64 = 30;

pub type OwnerId = u32;

pub const OWNER_FREE: OwnerId = 0;
pub const OWNER_READY: OwnerId = 1;
pub const MAX_OWNER_ID: OwnerId = 0x00FF_FFFF;

const OWNER_MASK: u32 = MAX_OWNER_ID;
const FLAGS_SHIFT: u32 = 24;

pub const FLAG_LOCAL: u8 = 0;
pub const FLAG_SHARED: u8 = 1 << 0;
const FLAG_DRAINING: u8 = 1 << 1;
const FLAG_CONTIGUOUS: u8 = 1 << 2;

const EPOCH_INACTIVE: u64 = u64::MAX;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PageMeta {
    owner_and_flags: u32,
    pub generation: u32,
}

const _: () = assert!(std::mem::size_of::<PageMeta>() == 8);

impl PageMeta {
    #[inline(always)]
    pub const fn owner(self) -> OwnerId {
        self.owner_and_flags & OWNER_MASK
    }

    #[inline(always)]
    pub const fn flags(self) -> u8 {
        (self.owner_and_flags >> FLAGS_SHIFT) as u8
    }

    #[inline(always)]
    fn set(&mut self, owner: OwnerId, flags: u8) {
        debug_assert!(owner <= MAX_OWNER_ID);
        self.owner_and_flags = (owner & OWNER_MASK) | ((flags as u32) << FLAGS_SHIFT);
    }

    #[inline(always)]
    fn add_flag(&mut self, flag: u8) {
        self.owner_and_flags |= (flag as u32) << FLAGS_SHIFT;
    }
}

#[repr(align(64))]
struct CachePaddedEpoch(AtomicU64);

pub struct LaneEpochs {
    global: CachePaddedEpoch,
    lanes: Box<[CachePaddedEpoch]>,
}

impl LaneEpochs {
    pub fn new(num_lanes: usize) -> Self {
        let count = num_lanes.max(1);
        let lanes = (0..count)
            .map(|_| CachePaddedEpoch(AtomicU64::new(EPOCH_INACTIVE)))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            global: CachePaddedEpoch(AtomicU64::new(1)),
            lanes,
        }
    }

    #[inline(always)]
    pub fn enter(&self, lane: usize) -> ReadEpochGuard<'_> {
        let idx = lane % self.lanes.len();
        let epoch = self.global.0.load(Ordering::Acquire);
        self.lanes[idx].0.store(epoch, Ordering::Release);
        ReadEpochGuard { epochs: self, idx }
    }

    #[inline(always)]
    pub fn advance(&self) -> u64 {
        self.global.0.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[inline]
    pub fn min_active_epoch(&self) -> u64 {
        let mut min_epoch = EPOCH_INACTIVE;
        for lane in &self.lanes {
            let e = lane.0.load(Ordering::Acquire);
            if e < min_epoch {
                min_epoch = e;
            }
        }
        min_epoch
    }
}

pub struct ReadEpochGuard<'a> {
    epochs: &'a LaneEpochs,
    idx: usize,
}

impl Drop for ReadEpochGuard<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.epochs.lanes[self.idx]
            .0
            .store(EPOCH_INACTIVE, Ordering::Release);
    }
}

pub type ShrinkerFn = Arc<dyn Fn(usize) -> usize + Send + Sync>;

struct ShrinkerEntry {
    owner: OwnerId,
    callback: ShrinkerFn,
}

#[derive(Debug, Clone, Copy)]
struct OwnerRecord {
    label: &'static str,
    pages: u32,
}

#[derive(Debug, Clone, Copy)]
struct DrainingExtent {
    start_page: u32,
    num_pages: u32,
    generation: u32,
    retire_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArenaConfig {
    pub max_bytes: usize,
    pub num_lanes: usize,
    pub ready_low_watermark_pages: usize,
    pub commit_stride_pages: usize,
}

impl Default for ArenaConfig {
    fn default() -> Self {
        Self {
            max_bytes: 256 * 1024 * 1024,
            num_lanes: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
            ready_low_watermark_pages: PAGES_PER_HUGE_PAGE * 2,
            commit_stride_pages: PAGES_PER_HUGE_PAGE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArenaStats {
    pub total_pages: usize,
    pub low_committed_pages: usize,
    pub high_committed_pages: usize,
    pub ready_pages: usize,
    pub draining_pages: usize,
    pub top_free_pages: usize,
    pub reserved_bytes: usize,
    pub registered_owners: usize,
}

enum VirtualBacking {
    #[cfg(target_os = "linux")]
    MmapReserved { len: usize },
    #[cfg(not(target_os = "linux"))]
    Heap(std::alloc::Layout),
}

struct ArenaState {
    meta: Box<[PageMeta]>,
    owners: Vec<OwnerRecord>,
    low_committed: usize,
    high_committed: usize,
    ready_pages: Vec<u32>,
    draining: Vec<DrainingExtent>,
    top_free_extents: Vec<(u32, u32)>,
    uncommitted_ready: Vec<(u32, u32)>,
    top_uncommitted_extents: Vec<(u32, u32)>,
    low_shrink_since_sec: u64,
    low_min_free_pages: usize,
    top_free_pages: usize,
    top_shrink_since_sec: u64,
    top_min_free_pages: usize,
}

impl ArenaState {
    #[inline(always)]
    fn is_valid_owner(&self, owner: OwnerId) -> bool {
        owner > OWNER_READY && (owner as usize) < self.owners.len()
    }

    #[inline(always)]
    fn add_owner_pages(&mut self, owner: OwnerId, delta: u32) {
        if let Some(rec) = self.owners.get_mut(owner as usize) {
            rec.pages = rec.pages.saturating_add(delta);
        }
    }

    #[inline(always)]
    fn sub_owner_pages(&mut self, owner: OwnerId, delta: u32) {
        if let Some(rec) = self.owners.get_mut(owner as usize) {
            rec.pages = rec.pages.saturating_sub(delta);
        }
    }
}

pub struct MemoryArena {
    base: NonNull<u8>,
    backing: VirtualBacking,
    total_pages: usize,
    ready_low_watermark: usize,
    commit_stride_pages: usize,
    epochs: LaneEpochs,
    state: Mutex<ArenaState>,
    shrinkers: Mutex<Vec<ShrinkerEntry>>,
}

// SAFETY: `base` points to an OS-reserved virtual region whose disjoint 4 KiB pages and
// contiguous extents are synchronized by `state` and `epochs` (QSBR) before reuse.
unsafe impl Send for MemoryArena {}
// SAFETY: Shared references synchronize metadata mutations via `state` and `shrinkers`,
// while shared readers access pages under `epochs`.
unsafe impl Sync for MemoryArena {}

impl std::fmt::Debug for MemoryArena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryArena")
            .field("total_pages", &self.total_pages)
            .field("reserved_bytes", &(self.total_pages * PAGE_SIZE))
            .finish()
    }
}

impl Drop for MemoryArena {
    fn drop(&mut self) {
        match self.backing {
            #[cfg(target_os = "linux")]
            VirtualBacking::MmapReserved { len } => {
                // SAFETY: `base` was returned by `libc::mmap` with exact length `len`.
                unsafe {
                    libc::munmap(self.base.as_ptr() as *mut libc::c_void, len);
                }
            }
            #[cfg(not(target_os = "linux"))]
            VirtualBacking::Heap(layout) => {
                // SAFETY: `base` was allocated with `std::alloc::alloc_zeroed(layout)`.
                unsafe {
                    std::alloc::dealloc(self.base.as_ptr(), layout);
                }
            }
        }
    }
}

fn align_up(value: usize, align: usize) -> usize {
    (value.saturating_add(align - 1)) & !(align - 1)
}

fn insert_coalesced_extent(extents: &mut Vec<(u32, u32)>, start_page: u32, num_pages: u32) {
    let pos = extents
        .binary_search_by_key(&start_page, |&(s, _)| s)
        .unwrap_or_else(|p| p);
    extents.insert(pos, (start_page, num_pages));

    if pos + 1 < extents.len() {
        let (cur_s, cur_l) = extents[pos];
        let (next_s, next_l) = extents[pos + 1];
        if cur_s + cur_l == next_s {
            extents[pos] = (cur_s, cur_l + next_l);
            extents.remove(pos + 1);
        }
    }
    if pos > 0 {
        let (prev_s, prev_l) = extents[pos - 1];
        let (cur_s, cur_l) = extents[pos];
        if prev_s + prev_l == cur_s {
            extents[pos - 1] = (prev_s, prev_l + cur_l);
            extents.remove(pos);
        }
    }
}

fn take_extent_at_least(extents: &mut Vec<(u32, u32)>, num_pages: usize) -> Option<u32> {
    let pos = extents
        .iter()
        .position(|&(_, len)| (len as usize) >= num_pages)?;
    let (start, len) = extents[pos];
    let rem = (len as usize) - num_pages;
    if rem == 0 {
        extents.remove(pos);
    } else {
        extents[pos] = (start + num_pages as u32, rem as u32);
    }
    Some(start)
}

fn recycle_extent_locked(
    st: &mut ArenaState,
    start_page: u32,
    num_pages: u32,
    prev_owner: OwnerId,
) {
    let start = start_page as usize;
    let is_contiguous = (st.meta[start].flags() & FLAG_CONTIGUOUS) != 0;
    if !is_contiguous {
        let meta = &mut st.meta[start];
        meta.set(OWNER_READY, 0);
        meta.generation = meta.generation.wrapping_add(1);
        st.ready_pages.push(start_page);
        st.sub_owner_pages(prev_owner, 1);
        st.add_owner_pages(OWNER_READY, 1);
        return;
    }

    let count = num_pages as usize;
    for idx in start..start + count {
        let meta = &mut st.meta[idx];
        meta.set(OWNER_FREE, 0);
        meta.generation = meta.generation.wrapping_add(1);
    }
    st.sub_owner_pages(prev_owner, num_pages);
    insert_coalesced_extent(&mut st.top_free_extents, start_page, num_pages);
    st.top_free_pages += count;
}

fn take_top_free_extent(
    st: &mut ArenaState,
    owner: OwnerId,
    num_pages: usize,
    flags: u8,
) -> Option<(u32, u32)> {
    let start = take_extent_at_least(&mut st.top_free_extents, num_pages)?;
    st.top_free_pages -= num_pages;
    if st.top_free_pages < st.top_min_free_pages {
        st.top_min_free_pages = st.top_free_pages;
    }
    let generation = mark_extent_meta(
        &mut st.meta,
        start as usize,
        num_pages,
        owner,
        flags | FLAG_CONTIGUOUS,
    );
    st.add_owner_pages(owner, num_pages as u32);
    Some((start, generation))
}

fn mark_extent_meta(
    meta: &mut [PageMeta],
    start: usize,
    num_pages: usize,
    owner: OwnerId,
    flags: u8,
) -> u32 {
    let generation = meta[start].generation.wrapping_add(1);
    for m in &mut meta[start..start + num_pages] {
        m.set(owner, flags);
        m.generation = generation;
    }
    generation
}

impl MemoryArena {
    pub fn new(config: ArenaConfig) -> Arc<Self> {
        let clamped_bytes = config.max_bytes.clamp(HUGE_PAGE_SIZE, MAX_ARENA_BYTES);
        let reserved_bytes = align_up(clamped_bytes, HUGE_PAGE_SIZE).min(MAX_ARENA_BYTES);
        let total_pages = reserved_bytes / PAGE_SIZE;

        #[cfg(target_os = "linux")]
        let (base, backing) = {
            // SAFETY: Anonymous PROT_NONE virtual reservation uses zero physical RSS until mprotect commit.
            let raw = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    reserved_bytes,
                    libc::PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            assert!(
                raw != libc::MAP_FAILED && !raw.is_null(),
                "MemoryArena virtual reservation failed for {reserved_bytes} bytes"
            );
            (
                NonNull::new(raw as *mut u8).unwrap(),
                VirtualBacking::MmapReserved {
                    len: reserved_bytes,
                },
            )
        };

        #[cfg(not(target_os = "linux"))]
        let (base, backing) = {
            let layout = std::alloc::Layout::from_size_align(reserved_bytes, PAGE_SIZE)
                .expect("invalid MemoryArena layout");
            // SAFETY: `layout.size() > 0` and alignment is a power of two.
            let raw = unsafe { std::alloc::alloc_zeroed(layout) };
            assert!(!raw.is_null(), "MemoryArena heap allocation failed");
            (NonNull::new(raw).unwrap(), VirtualBacking::Heap(layout))
        };

        let meta = vec![PageMeta::default(); total_pages].into_boxed_slice();
        let owners = vec![
            OwnerRecord {
                label: "free",
                pages: 0,
            },
            OwnerRecord {
                label: "ready",
                pages: 0,
            },
        ];
        let commit_stride_pages = config.commit_stride_pages.clamp(1, total_pages);
        let ready_low_watermark = config.ready_low_watermark_pages.min(total_pages);

        Arc::new(Self {
            base,
            backing,
            total_pages,
            ready_low_watermark,
            commit_stride_pages,
            epochs: LaneEpochs::new(config.num_lanes),
            state: Mutex::new(ArenaState {
                meta,
                owners,
                low_committed: 0,
                high_committed: total_pages,
                ready_pages: Vec::with_capacity(ready_low_watermark.max(256)),
                draining: Vec::new(),
                top_free_extents: Vec::new(),
                uncommitted_ready: Vec::new(),
                top_uncommitted_extents: Vec::new(),
                low_shrink_since_sec: 0,
                low_min_free_pages: 0,
                top_free_pages: 0,
                top_shrink_since_sec: 0,
                top_min_free_pages: 0,
            }),
            shrinkers: Mutex::new(Vec::new()),
        })
    }

    pub fn register_owner(&self, label: &'static str) -> OwnerId {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let id = st.owners.len() as OwnerId;
        assert!(
            id <= MAX_OWNER_ID,
            "MemoryArena 24-bit owner space exhausted"
        );
        st.owners.push(OwnerRecord { label, pages: 0 });
        id
    }

    pub fn owner_label(&self, owner: OwnerId) -> Option<&'static str> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.owners.get(owner as usize).map(|r| r.label)
    }

    #[inline(always)]
    pub fn base_ptr(&self) -> *mut u8 {
        self.base.as_ptr()
    }

    #[inline(always)]
    pub fn total_pages(&self) -> usize {
        self.total_pages
    }

    #[inline(always)]
    pub fn page_ptr(&self, page_idx: u32) -> *mut u8 {
        debug_assert!((page_idx as usize) < self.total_pages);
        // SAFETY: Caller passes an owned `page_idx < self.total_pages`, staying inside the reserved extent.
        unsafe { self.base.as_ptr().add((page_idx as usize) * PAGE_SIZE) }
    }

    #[inline(always)]
    pub fn enter_read_epoch(&self, lane: usize) -> ReadEpochGuard<'_> {
        self.epochs.enter(lane)
    }

    pub fn owner_pages(&self, owner: OwnerId) -> u32 {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.owners.get(owner as usize).map_or(0, |r| r.pages)
    }

    pub fn owner_bytes(&self, owner: OwnerId) -> usize {
        (self.owner_pages(owner) as usize) * PAGE_SIZE
    }

    pub fn stats(&self) -> ArenaStats {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let top_free_pages = st
            .top_free_extents
            .iter()
            .map(|(_, len)| *len as usize)
            .sum();
        let low_uncommitted: usize = st
            .uncommitted_ready
            .iter()
            .map(|(_, len)| *len as usize)
            .sum();
        let top_uncommitted: usize = st
            .top_uncommitted_extents
            .iter()
            .map(|(_, len)| *len as usize)
            .sum();
        let draining_pages = st.draining.iter().map(|e| e.num_pages as usize).sum();
        ArenaStats {
            total_pages: self.total_pages,
            low_committed_pages: st.low_committed.saturating_sub(low_uncommitted),
            high_committed_pages: (self.total_pages - st.high_committed)
                .saturating_sub(top_uncommitted),
            ready_pages: st.ready_pages.len(),
            draining_pages,
            top_free_pages,
            reserved_bytes: self.total_pages * PAGE_SIZE,
            registered_owners: st.owners.len().saturating_sub(2),
        }
    }

    pub fn register_shrinker(&self, owner: OwnerId, callback: ShrinkerFn) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            st.is_valid_owner(owner),
            "shrinker owner {owner} is not registered"
        );
        drop(st);
        let mut list = self.shrinkers.lock().unwrap_or_else(|e| e.into_inner());
        list.push(ShrinkerEntry { owner, callback });
    }

    fn commit_range(&self, start_page: usize, num_pages: usize) -> bool {
        if num_pages == 0 {
            return true;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies strictly inside the reserved mmap.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                if libc::mprotect(ptr, byte_len, libc::PROT_READ | libc::PROT_WRITE) != 0 {
                    return false;
                }
                if byte_len >= HUGE_PAGE_SIZE {
                    let _ = libc::madvise(ptr, byte_len, libc::MADV_HUGEPAGE);
                }
                let byte_ptr = self.base.as_ptr().add(byte_offset);
                for p in 0..num_pages {
                    std::ptr::write_volatile(byte_ptr.add(p * PAGE_SIZE), 0);
                }
            }
        }
        true
    }

    fn decommit_range(&self, start_page: usize, num_pages: usize) {
        if num_pages == 0 {
            return;
        }
        debug_assert!(start_page + num_pages <= self.total_pages);
        #[cfg(target_os = "linux")]
        {
            let byte_offset = start_page * PAGE_SIZE;
            let byte_len = num_pages * PAGE_SIZE;
            // SAFETY: `[byte_offset .. byte_offset + byte_len]` lies inside the reserved mmap,
            // and the caller holds exclusive ownership of these free pages detached from `ArenaState`.
            unsafe {
                let ptr = self.base.as_ptr().add(byte_offset) as *mut libc::c_void;
                let _ = libc::madvise(ptr, byte_len, libc::MADV_DONTNEED);
                let _ = libc::mprotect(ptr, byte_len, libc::PROT_NONE);
            }
        }
    }

    fn reap_draining_locked(&self, st: &mut ArenaState) -> usize {
        if st.draining.is_empty() {
            return 0;
        }
        let min_active = self.epochs.min_active_epoch();
        let mut reclaimed = 0usize;
        let mut write_idx = 0usize;

        for read_idx in 0..st.draining.len() {
            let entry = st.draining[read_idx];
            if entry.retire_epoch < min_active {
                let meta = st.meta[entry.start_page as usize];
                if meta.generation == entry.generation && (meta.flags() & FLAG_DRAINING) != 0 {
                    let prev_owner = meta.owner();
                    recycle_extent_locked(st, entry.start_page, entry.num_pages, prev_owner);
                    reclaimed += entry.num_pages as usize;
                }
            } else {
                st.draining[write_idx] = entry;
                write_idx += 1;
            }
        }
        st.draining.truncate(write_idx);
        reclaimed
    }

    fn commit_bottom_locked(&self, st: &mut ArenaState, target_pages: usize) -> usize {
        let mut committed = 0usize;
        while committed < target_pages {
            let Some((start, len)) = st.uncommitted_ready.pop() else {
                break;
            };
            let take = (len as usize).min(target_pages - committed);
            if !self.commit_range(start as usize, take) {
                insert_coalesced_extent(&mut st.uncommitted_ready, start, len);
                return committed;
            }
            if take < len as usize {
                insert_coalesced_extent(
                    &mut st.uncommitted_ready,
                    start + take as u32,
                    len - take as u32,
                );
            }
            st.ready_pages.reserve(take);
            for p in (start as usize..start as usize + take).rev() {
                st.meta[p].set(OWNER_READY, 0);
                st.ready_pages.push(p as u32);
            }
            st.add_owner_pages(OWNER_READY, take as u32);
            committed += take;
        }

        if committed >= target_pages {
            return committed;
        }

        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail == 0 {
            return committed;
        }
        let to_commit = (target_pages - committed).min(avail);
        let start = st.low_committed;
        if !self.commit_range(start, to_commit) {
            return committed;
        }
        st.low_committed += to_commit;
        st.ready_pages.reserve(to_commit);
        for p in (start..start + to_commit).rev() {
            st.meta[p].set(OWNER_READY, 0);
            st.ready_pages.push(p as u32);
        }
        st.add_owner_pages(OWNER_READY, to_commit as u32);
        committed + to_commit
    }

    fn shrink_idle_batches_at(&self, now_sec: u64) -> usize {
        const MAX_BATCHES_PER_TICK: usize = 16;

        let stride = self.commit_stride_pages.max(1);
        let low_warm_cap = self.ready_low_watermark.max(stride);
        let top_warm_cap = 0usize;

        let (low_blocks, top_blocks) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());

            let cur_low = st.ready_pages.len();
            let mut low_blocks: Vec<(u32, u32)> = Vec::new();
            if cur_low < low_warm_cap + stride {
                st.low_shrink_since_sec = 0;
                st.low_min_free_pages = cur_low;
            } else if st.low_shrink_since_sec == 0 || st.low_min_free_pages < low_warm_cap + stride
            {
                st.low_shrink_since_sec = now_sec;
                st.low_min_free_pages = cur_low;
            } else if now_sec.saturating_sub(st.low_shrink_since_sec) >= SHRINK_IDLE_SECS {
                let mut budget =
                    ((st.low_min_free_pages - low_warm_cap) / stride).min(MAX_BATCHES_PER_TICK);
                let mut block_start = 0usize;
                while block_start + stride <= st.low_committed && budget > 0 {
                    if st.meta[block_start..block_start + stride]
                        .iter()
                        .all(|m| m.owner() == OWNER_READY)
                    {
                        for m in &mut st.meta[block_start..block_start + stride] {
                            m.set(OWNER_FREE, 0);
                        }
                        if let Some(last) = low_blocks.last_mut()
                            && last.0 as usize + last.1 as usize == block_start
                        {
                            last.1 += stride as u32;
                        } else {
                            low_blocks.push((block_start as u32, stride as u32));
                        }
                        budget -= 1;
                    }
                    block_start += stride;
                }
                if !low_blocks.is_empty() {
                    let removed: usize = low_blocks.iter().map(|(_, l)| *l as usize).sum();
                    let st_ref = &mut *st;
                    st_ref
                        .ready_pages
                        .retain(|&p| st_ref.meta[p as usize].owner() == OWNER_READY);
                    st.sub_owner_pages(OWNER_READY, removed as u32);
                    st.low_min_free_pages = st.ready_pages.len();
                    if st.ready_pages.len() < low_warm_cap + stride {
                        st.low_shrink_since_sec = 0;
                    }
                }
            }

            let cur_top = st.top_free_pages;
            let mut top_blocks: Vec<(u32, u32)> = Vec::new();
            if cur_top < top_warm_cap + stride {
                st.top_shrink_since_sec = 0;
                st.top_min_free_pages = cur_top;
            } else if st.top_shrink_since_sec == 0 || st.top_min_free_pages < top_warm_cap + stride
            {
                st.top_shrink_since_sec = now_sec;
                st.top_min_free_pages = cur_top;
            } else if now_sec.saturating_sub(st.top_shrink_since_sec) >= SHRINK_IDLE_SECS {
                let mut budget =
                    ((st.top_min_free_pages - top_warm_cap) / stride).min(MAX_BATCHES_PER_TICK);
                let mut next_extents = Vec::with_capacity(st.top_free_extents.len());
                let mut taken_total = 0usize;

                for &(start, len) in &st.top_free_extents {
                    let s = start as usize;
                    let end = s + len as usize;
                    let aligned_start = s.div_ceil(stride) * stride;
                    let aligned_end = (end / stride) * stride;
                    if budget > 0 && aligned_end > aligned_start {
                        let take_blocks = ((aligned_end - aligned_start) / stride).min(budget);
                        let take_pages = take_blocks * stride;
                        if aligned_start > s {
                            next_extents.push((start, (aligned_start - s) as u32));
                        }
                        top_blocks.push((aligned_start as u32, take_pages as u32));
                        if aligned_start + take_pages < end {
                            next_extents.push((
                                (aligned_start + take_pages) as u32,
                                (end - (aligned_start + take_pages)) as u32,
                            ));
                        }
                        budget -= take_blocks;
                        taken_total += take_pages;
                    } else {
                        next_extents.push((start, len));
                    }
                }

                if taken_total > 0 {
                    st.top_free_extents = next_extents;
                    st.top_free_pages -= taken_total;
                    st.top_min_free_pages = st.top_free_pages;
                    if st.top_free_pages < top_warm_cap + stride {
                        st.top_shrink_since_sec = 0;
                    }
                }
            }

            (low_blocks, top_blocks)
        };

        if low_blocks.is_empty() && top_blocks.is_empty() {
            return 0;
        }

        let mut decommitted = 0usize;
        for &(start, len) in &low_blocks {
            self.decommit_range(start as usize, len as usize);
            decommitted += len as usize;
        }
        for &(start, len) in &top_blocks {
            self.decommit_range(start as usize, len as usize);
            decommitted += len as usize;
        }

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for (start, len) in low_blocks {
            insert_coalesced_extent(&mut st.uncommitted_ready, start, len);
        }
        while let Some(&(s, len)) = st.uncommitted_ready.last() {
            if (s + len) as usize == st.low_committed {
                st.uncommitted_ready.pop();
                st.low_committed -= len as usize;
            } else {
                break;
            }
        }

        for (start, len) in top_blocks {
            insert_coalesced_extent(&mut st.top_uncommitted_extents, start, len);
        }
        while let Some(&(s, len)) = st.top_uncommitted_extents.first() {
            if s as usize == st.high_committed {
                st.top_uncommitted_extents.remove(0);
                st.high_committed += len as usize;
            } else {
                break;
            }
        }

        decommitted
    }

    pub fn maintain_ready_reserve(&self) -> (usize, usize) {
        self.maintain_ready_reserve_at(crate::clock::coarse_sec())
    }

    fn maintain_ready_reserve_at(&self, now_sec: u64) -> (usize, usize) {
        let (reaped, committed) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let reaped = self.reap_draining_locked(&mut st);
            let mut committed = 0usize;
            if st.ready_pages.len() < self.ready_low_watermark {
                let needed =
                    (self.ready_low_watermark - st.ready_pages.len()).max(self.commit_stride_pages);
                committed = self.commit_bottom_locked(&mut st, needed);
            }
            (reaped, committed)
        };
        self.shrink_idle_batches_at(now_sec);
        (reaped, committed)
    }

    pub fn reap_draining(&self) -> usize {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.reap_draining_locked(&mut st)
    }

    fn reclaim_owner(&self, owner: OwnerId, needed_pages: usize) -> usize {
        if owner <= OWNER_READY || needed_pages == 0 {
            return 0;
        }
        let callbacks: Vec<ShrinkerFn> = {
            let list = self.shrinkers.lock().unwrap_or_else(|e| e.into_inner());
            list.iter()
                .filter(|entry| entry.owner == owner)
                .map(|entry| Arc::clone(&entry.callback))
                .collect()
        };

        let mut reclaimed = 0usize;
        for cb in callbacks {
            if reclaimed >= needed_pages {
                break;
            }
            reclaimed += cb(needed_pages - reclaimed);
        }
        reclaimed
    }

    pub fn acquire(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
        flags: u8,
    ) -> Option<ArenaRegion> {
        if owner <= OWNER_READY || owner > MAX_OWNER_ID || num_pages == 0 {
            return None;
        }
        let caller_flags = flags & FLAG_SHARED;
        if let Some(region) = self.try_acquire_once(owner, num_pages, caller_flags) {
            return Some(region);
        }
        if self.reclaim_owner(owner, num_pages) > 0 {
            return self.try_acquire_once(owner, num_pages, caller_flags);
        }
        None
    }

    fn try_acquire_once(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
        flags: u8,
    ) -> Option<ArenaRegion> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_valid_owner(owner) {
            return None;
        }

        if num_pages == 1 {
            if st.ready_pages.is_empty() {
                self.reap_draining_locked(&mut st);
            }
            if st.ready_pages.is_empty() {
                self.commit_bottom_locked(&mut st, self.commit_stride_pages.max(1));
            }
            let page_idx = st.ready_pages.pop()?;
            let rem = st.ready_pages.len();
            if rem < st.low_min_free_pages {
                st.low_min_free_pages = rem;
            }
            let meta = &mut st.meta[page_idx as usize];
            debug_assert_eq!(meta.owner(), OWNER_READY);
            meta.set(owner, flags);
            meta.generation = meta.generation.wrapping_add(1);
            let generation = meta.generation;
            st.sub_owner_pages(OWNER_READY, 1);
            st.add_owner_pages(owner, 1);
            return Some(ArenaRegion::new(
                Arc::clone(self),
                page_idx,
                1,
                owner,
                flags,
                generation,
            ));
        }

        if let Some((start, generation)) = take_top_free_extent(&mut st, owner, num_pages, flags) {
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        if self.reap_draining_locked(&mut st) > 0
            && let Some((start, generation)) =
                take_top_free_extent(&mut st, owner, num_pages, flags)
        {
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail >= num_pages {
            let start = st.high_committed - num_pages;
            if !self.commit_range(start, num_pages) {
                return None;
            }
            st.high_committed = start;
            let generation = mark_extent_meta(
                &mut st.meta,
                start,
                num_pages,
                owner,
                flags | FLAG_CONTIGUOUS,
            );
            st.add_owner_pages(owner, num_pages as u32);
            return Some(ArenaRegion::new(
                Arc::clone(self),
                start as u32,
                num_pages as u32,
                owner,
                flags,
                generation,
            ));
        }

        let start = take_extent_at_least(&mut st.top_uncommitted_extents, num_pages)?;
        if !self.commit_range(start as usize, num_pages) {
            insert_coalesced_extent(&mut st.top_uncommitted_extents, start, num_pages as u32);
            return None;
        }
        let generation = mark_extent_meta(
            &mut st.meta,
            start as usize,
            num_pages,
            owner,
            flags | FLAG_CONTIGUOUS,
        );
        st.add_owner_pages(owner, num_pages as u32);
        Some(ArenaRegion::new(
            Arc::clone(self),
            start,
            num_pages as u32,
            owner,
            flags,
            generation,
        ))
    }

    pub(super) fn release_region(
        &self,
        start_page: u32,
        num_pages: u32,
        owner: OwnerId,
        generation: u32,
    ) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let start = start_page as usize;
        let count = num_pages as usize;
        if count == 0 || start + count > st.meta.len() {
            return false;
        }
        for idx in start..start + count {
            let meta = st.meta[idx];
            if meta.owner() != owner
                || meta.generation != generation
                || (meta.flags() & FLAG_DRAINING) != 0
            {
                return false;
            }
        }

        let is_shared = (st.meta[start].flags() & FLAG_SHARED) != 0;
        if is_shared {
            let retire_epoch = self.epochs.advance();
            if self.epochs.min_active_epoch() <= retire_epoch {
                for idx in start..start + count {
                    st.meta[idx].add_flag(FLAG_DRAINING);
                }
                st.draining.push(DrainingExtent {
                    start_page,
                    num_pages,
                    generation,
                    retire_epoch,
                });
                return true;
            }
        }

        recycle_extent_locked(&mut st, start_page, num_pages, owner);
        true
    }
}

static GLOBAL_ARENA: OnceLock<Arc<MemoryArena>> = OnceLock::new();

pub fn init_global_memory_arena(config: ArenaConfig) -> &'static Arc<MemoryArena> {
    GLOBAL_ARENA.get_or_init(|| MemoryArena::new(config))
}

#[inline]
pub fn global_memory_arena() -> &'static Arc<MemoryArena> {
    GLOBAL_ARENA.get_or_init(|| MemoryArena::new(ArenaConfig::default()))
}

pub fn register_global_owner(label: &'static str) -> OwnerId {
    global_memory_arena().register_owner(label)
}

pub fn acquire_or_dedicated(owner: OwnerId, num_pages: usize, flags: u8) -> ArenaRegion {
    let pages = num_pages.max(1);
    let global = global_memory_arena();
    if let Some(region) = global.acquire(owner, pages, flags) {
        return region;
    }
    let label = global.owner_label(owner).unwrap_or("dedicated");
    let bytes = pages.saturating_mul(PAGE_SIZE).max(HUGE_PAGE_SIZE);
    let dedicated = MemoryArena::new(ArenaConfig {
        max_bytes: bytes,
        num_lanes: 1,
        ready_low_watermark_pages: 0,
        commit_stride_pages: PAGES_PER_HUGE_PAGE,
    });
    let dedicated_owner = dedicated.register_owner(label);
    dedicated
        .acquire(dedicated_owner, pages, flags)
        .expect("dedicated MemoryArena allocation failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn acquire_local_single_and_owner_isolation() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 4 * 1024 * 1024,
            num_lanes: 2,
            ready_low_watermark_pages: 16,
            commit_stride_pages: 16,
        });
        let io_owner = arena.register_owner("io_burst");
        let wrong_owner = arena.register_owner("other");
        assert_ne!(io_owner, wrong_owner);
        assert_eq!(arena.owner_label(io_owner), Some("io_burst"));

        let (reaped, committed) = arena.maintain_ready_reserve();
        assert_eq!(reaped, 0);
        assert!(committed >= 16);
        assert_eq!(arena.owner_pages(OWNER_READY), committed as u32);

        let mut p = arena.acquire(io_owner, 1, FLAG_LOCAL).unwrap();
        p[..4].copy_from_slice(b"veld");
        assert_eq!(&p[..4], b"veld");
        assert_eq!(arena.owner_pages(io_owner), 1);

        assert!(!arena.release_region(p.start_page(), 1, wrong_owner, p.generation()));
        assert_eq!(arena.owner_pages(io_owner), 1);

        drop(p);
        assert_eq!(arena.owner_pages(io_owner), 0);
        assert_eq!(arena.owner_pages(OWNER_READY), committed as u32);
    }

    #[test]
    fn qsbr_epoch_reclaim_single_and_multi() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 2 * 1024 * 1024,
            num_lanes: 2,
            ready_low_watermark_pages: 4,
            commit_stride_pages: 4,
        });
        let owner = arena.register_owner("http_cache");

        let mut single = arena.acquire(owner, 1, FLAG_SHARED).unwrap();
        single[..11].copy_from_slice(b"hello-cache");
        single.set_len(11);
        assert_eq!(single.as_slice(), b"hello-cache");

        let multi = arena.acquire(owner, 4, FLAG_SHARED).unwrap();
        assert_eq!(arena.owner_pages(owner), 5);

        let guard = arena.enter_read_epoch(0);
        drop(single);
        drop(multi);
        assert_eq!(arena.stats().draining_pages, 5);
        assert_eq!(arena.reap_draining(), 0);

        drop(guard);
        assert_eq!(arena.reap_draining(), 5);
        assert_eq!(arena.stats().draining_pages, 0);
        assert_eq!(arena.stats().top_free_pages, 4);
        assert_eq!(arena.owner_pages(owner), 0);
    }

    #[test]
    fn owner_reclaim() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: HUGE_PAGE_SIZE,
            num_lanes: 1,
            ready_low_watermark_pages: 0,
            commit_stride_pages: PAGES_PER_HUGE_PAGE,
        });
        let cache_owner = arena.register_owner("http_cache");
        let other_owner = arena.register_owner("io_burst");

        let cache_held: Arc<Mutex<Vec<ArenaRegion>>> = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..PAGES_PER_HUGE_PAGE {
            cache_held
                .lock()
                .unwrap()
                .push(arena.acquire(cache_owner, 1, FLAG_LOCAL).unwrap());
        }

        let shrink_calls = Arc::new(AtomicUsize::new(0));
        let held_ref = Arc::clone(&cache_held);
        let calls_ref = Arc::clone(&shrink_calls);
        arena.register_shrinker(
            cache_owner,
            Arc::new(move |need| {
                calls_ref.fetch_add(1, Ordering::Relaxed);
                let mut g = held_ref.lock().unwrap();
                let mut freed = 0;
                while freed < need {
                    if g.pop().is_some() {
                        freed += 1;
                    } else {
                        break;
                    }
                }
                freed
            }),
        );

        assert!(arena.acquire(other_owner, 1, FLAG_LOCAL).is_none());
        assert_eq!(shrink_calls.load(Ordering::Relaxed), 0);

        let same_owner = arena.acquire(cache_owner, 1, FLAG_LOCAL);
        assert!(same_owner.is_some());
        assert_eq!(shrink_calls.load(Ordering::Relaxed), 1);
        assert_eq!(arena.owner_pages(cache_owner), PAGES_PER_HUGE_PAGE as u32);
    }

    #[test]
    fn top_down_contiguous_coalesce() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 2 * 1024 * 1024,
            num_lanes: 1,
            ready_low_watermark_pages: 0,
            commit_stride_pages: 16,
        });
        let owner = arena.register_owner("plugin_arena");

        let mut r1 = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
        let r2 = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
        r1[0] = 0xAA;
        assert_eq!(r1.len_bytes(), 8 * PAGE_SIZE);
        assert_eq!(arena.owner_pages(owner), 16);

        drop(r1);
        drop(r2);
        assert_eq!(arena.owner_pages(owner), 0);
        assert_eq!(arena.stats().top_free_pages, 16);

        let r3 = arena.acquire(owner, 16, FLAG_LOCAL).unwrap();
        assert_eq!(r3.num_pages(), 16);
        assert_eq!(arena.stats().top_free_pages, 0);
    }

    #[test]
    fn batch_shrink_and_recommit() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 4 * 1024 * 1024,
            num_lanes: 1,
            ready_low_watermark_pages: 16,
            commit_stride_pages: 16,
        });
        let owner = arena.register_owner("spike_io");

        let mut single_spike: Vec<_> = (0..160)
            .map(|_| arena.acquire(owner, 1, FLAG_LOCAL).unwrap())
            .collect();
        let live_in_block0 = single_spike.remove(0);
        let top_spike: Vec<_> = (0..10)
            .map(|_| arena.acquire(owner, 16, FLAG_LOCAL).unwrap())
            .collect();
        let top_pinned = arena.acquire(owner, 8, FLAG_LOCAL).unwrap();
        drop(single_spike);
        drop(top_spike);

        let before = arena.stats();
        assert!(before.low_committed_pages >= 160);
        assert!(before.high_committed_pages >= 168);

        arena.maintain_ready_reserve_at(100);
        assert_eq!(
            arena.stats().low_committed_pages,
            before.low_committed_pages
        );

        let blip = arena.acquire(owner, 1, FLAG_LOCAL).unwrap();
        drop(blip);
        arena.maintain_ready_reserve_at(129);
        assert_eq!(
            arena.stats().low_committed_pages,
            before.low_committed_pages
        );
        assert_eq!(
            arena.stats().high_committed_pages,
            before.high_committed_pages
        );

        arena.maintain_ready_reserve_at(130);

        let after = arena.stats();
        assert!(after.low_committed_pages < before.low_committed_pages);
        assert!(after.low_committed_pages >= 16);
        assert_eq!(after.high_committed_pages, 8);
        assert_eq!(after.top_free_pages, 0);

        drop(live_in_block0);
        drop(top_pinned);
        arena.maintain_ready_reserve_at(165);

        let mut recommitted_low = arena.acquire(owner, 1, FLAG_LOCAL).unwrap();
        recommitted_low[0] = 0x5A;
        assert_eq!(recommitted_low[0], 0x5A);

        let mut recommitted_high = arena.acquire(owner, 64, FLAG_LOCAL).unwrap();
        recommitted_high[PAGE_SIZE] = 0x7E;
        assert_eq!(recommitted_high[PAGE_SIZE], 0x7E);
    }
}
