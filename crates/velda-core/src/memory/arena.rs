use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::page::{ContiguousRegion, LocalPage, SharedPage};

pub const PAGE_SIZE: usize = 4096;
pub const HUGE_PAGE_SIZE: usize = 2 * 1024 * 1024;
pub const GIGANTIC_PAGE_SIZE: usize = 1024 * 1024 * 1024;
pub const PAGES_PER_HUGE_PAGE: usize = HUGE_PAGE_SIZE / PAGE_SIZE;

pub type OwnerId = u32;

pub const OWNER_FREE: OwnerId = 0;
pub const OWNER_READY: OwnerId = 1;
pub const MAX_OWNER_ID: OwnerId = 0x00FF_FFFF;

const OWNER_MASK: u32 = MAX_OWNER_ID;
const FLAGS_SHIFT: u32 = 24;

pub(super) const FLAG_LOCAL: u8 = 1 << 0;
pub(super) const FLAG_SHARED: u8 = 1 << 1;
pub(super) const FLAG_SEALED: u8 = 1 << 2;
pub(super) const FLAG_DRAINING: u8 = 1 << 3;
pub(super) const FLAG_CONTIGUOUS: u8 = 1 << 4;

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
struct DrainingPage {
    page_idx: u32,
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
    draining: Vec<DrainingPage>,
    top_free_extents: Vec<(u32, u32)>,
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
// contiguous slices are synchronized by `state` and `epochs` (QSBR) before reuse.
unsafe impl Send for MemoryArena {}
// SAFETY: Shared references synchronize metadata mutations via `state` and `shrinkers`,
// while readers access immutable sealed pages under `epochs`.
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

impl MemoryArena {
    pub fn new(config: ArenaConfig) -> Arc<Self> {
        let reserved_bytes = align_up(config.max_bytes.max(HUGE_PAGE_SIZE), HUGE_PAGE_SIZE);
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
        let commit_stride_pages = align_up(
            config.commit_stride_pages.max(1),
            PAGES_PER_HUGE_PAGE.min(total_pages),
        )
        .min(total_pages);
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
        ArenaStats {
            total_pages: self.total_pages,
            low_committed_pages: st.low_committed,
            high_committed_pages: self.total_pages - st.high_committed,
            ready_pages: st.ready_pages.len(),
            draining_pages: st.draining.len(),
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
                let meta = &mut st.meta[entry.page_idx as usize];
                if meta.generation == entry.generation && (meta.flags() & FLAG_DRAINING) != 0 {
                    let prev_owner = meta.owner();
                    meta.set(OWNER_READY, 0);
                    meta.generation = meta.generation.wrapping_add(1);
                    st.sub_owner_pages(prev_owner, 1);
                    st.add_owner_pages(OWNER_READY, 1);
                    st.ready_pages.push(entry.page_idx);
                    reclaimed += 1;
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
        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail == 0 {
            return 0;
        }
        let to_commit = target_pages.min(avail);
        let start = st.low_committed;
        if !self.commit_range(start, to_commit) {
            return 0;
        }
        st.low_committed += to_commit;
        st.ready_pages.reserve(to_commit);
        for p in (start..start + to_commit).rev() {
            st.meta[p].set(OWNER_READY, 0);
            st.ready_pages.push(p as u32);
        }
        st.add_owner_pages(OWNER_READY, to_commit as u32);
        to_commit
    }

    pub fn maintain_ready_reserve(&self) -> (usize, usize) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let reaped = self.reap_draining_locked(&mut st);
        let mut committed = 0usize;
        if st.ready_pages.len() < self.ready_low_watermark {
            let needed =
                (self.ready_low_watermark - st.ready_pages.len()).max(self.commit_stride_pages);
            committed = self.commit_bottom_locked(&mut st, needed);
        }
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

    pub(super) fn alloc_raw_pages(
        &self,
        owner: OwnerId,
        flags: u8,
        count: usize,
        out: &mut Vec<(u32, u32)>,
    ) -> usize {
        if owner <= OWNER_READY || owner > MAX_OWNER_ID || count == 0 {
            return 0;
        }

        let mut acquired = self.try_alloc_raw_pages_once(owner, flags, count, out);
        if acquired < count {
            let deficit = count - acquired;
            if self.reclaim_owner(owner, deficit) > 0 {
                acquired += self.try_alloc_raw_pages_once(owner, flags, count - acquired, out);
            }
        }
        acquired
    }

    fn try_alloc_raw_pages_once(
        &self,
        owner: OwnerId,
        flags: u8,
        count: usize,
        out: &mut Vec<(u32, u32)>,
    ) -> usize {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_valid_owner(owner) {
            return 0;
        }
        if st.ready_pages.len() < count {
            self.reap_draining_locked(&mut st);
        }
        if st.ready_pages.len() < count {
            let deficit = (count - st.ready_pages.len()).max(self.commit_stride_pages);
            self.commit_bottom_locked(&mut st, deficit);
        }

        let take = count.min(st.ready_pages.len());
        if take == 0 {
            return 0;
        }

        out.reserve(take);
        for _ in 0..take {
            let page_idx = st.ready_pages.pop().unwrap();
            let meta = &mut st.meta[page_idx as usize];
            debug_assert_eq!(meta.owner(), OWNER_READY);
            meta.set(owner, flags);
            meta.generation = meta.generation.wrapping_add(1);
            out.push((page_idx, meta.generation));
        }
        st.sub_owner_pages(OWNER_READY, take as u32);
        st.add_owner_pages(owner, take as u32);
        take
    }

    pub fn alloc_page_local(self: &Arc<Self>, owner: OwnerId) -> Option<LocalPage> {
        let mut tmp = Vec::with_capacity(1);
        if self.alloc_raw_pages(owner, FLAG_LOCAL, 1, &mut tmp) == 0 {
            return None;
        }
        let (page_idx, generation) = tmp[0];
        Some(LocalPage::new(
            Arc::clone(self),
            page_idx,
            owner,
            generation,
        ))
    }

    pub fn alloc_page_shared(self: &Arc<Self>, owner: OwnerId) -> Option<SharedPage> {
        let mut tmp = Vec::with_capacity(1);
        if self.alloc_raw_pages(owner, FLAG_SHARED, 1, &mut tmp) == 0 {
            return None;
        }
        let (page_idx, generation) = tmp[0];
        Some(SharedPage::new(
            Arc::clone(self),
            page_idx,
            owner,
            generation,
        ))
    }

    pub fn release_page_with_owner(&self, owner: OwnerId, page_idx: u32, generation: u32) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(meta) = st.meta.get_mut(page_idx as usize) else {
            return false;
        };
        if meta.owner() != owner || meta.generation != generation {
            return false;
        }
        let flags = meta.flags();
        if (flags & FLAG_LOCAL) != 0 {
            meta.set(OWNER_READY, 0);
            meta.generation = meta.generation.wrapping_add(1);
            st.ready_pages.push(page_idx);
            st.sub_owner_pages(owner, 1);
            st.add_owner_pages(OWNER_READY, 1);
            return true;
        }
        if (flags & FLAG_SHARED) != 0 {
            let retire_epoch = self.epochs.advance();
            if self.epochs.min_active_epoch() > retire_epoch {
                meta.set(OWNER_READY, 0);
                meta.generation = meta.generation.wrapping_add(1);
                st.ready_pages.push(page_idx);
                st.sub_owner_pages(owner, 1);
                st.add_owner_pages(OWNER_READY, 1);
            } else {
                meta.add_flag(FLAG_DRAINING);
                st.draining.push(DrainingPage {
                    page_idx,
                    generation,
                    retire_epoch,
                });
            }
            return true;
        }
        false
    }

    pub(super) fn seal_shared_page(&self, page_idx: u32, owner: OwnerId, generation: u32) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(meta) = st.meta.get_mut(page_idx as usize) else {
            return false;
        };
        if meta.owner() != owner
            || meta.generation != generation
            || (meta.flags() & FLAG_SHARED) == 0
        {
            return false;
        }
        meta.add_flag(FLAG_SEALED);
        true
    }

    pub(super) fn release_local_page(
        &self,
        page_idx: u32,
        owner: OwnerId,
        generation: u32,
    ) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(meta) = st.meta.get_mut(page_idx as usize) else {
            return false;
        };
        if meta.owner() != owner
            || meta.generation != generation
            || (meta.flags() & FLAG_LOCAL) == 0
        {
            return false;
        }
        meta.set(OWNER_READY, 0);
        meta.generation = meta.generation.wrapping_add(1);
        st.ready_pages.push(page_idx);
        st.sub_owner_pages(owner, 1);
        st.add_owner_pages(OWNER_READY, 1);
        true
    }

    pub(super) fn release_local_pages_batch(&self, owner: OwnerId, pages: &[(u32, u32)]) -> usize {
        if pages.is_empty() {
            return 0;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.ready_pages.reserve(pages.len());
        let mut released = 0u32;
        for &(page_idx, generation) in pages {
            let Some(meta) = st.meta.get_mut(page_idx as usize) else {
                continue;
            };
            if meta.owner() != owner
                || meta.generation != generation
                || (meta.flags() & FLAG_LOCAL) == 0
            {
                continue;
            }
            meta.set(OWNER_READY, 0);
            meta.generation = meta.generation.wrapping_add(1);
            st.ready_pages.push(page_idx);
            released += 1;
        }
        if released > 0 {
            st.sub_owner_pages(owner, released);
            st.add_owner_pages(OWNER_READY, released);
        }
        released as usize
    }

    pub(super) fn retire_shared_page(
        &self,
        page_idx: u32,
        owner: OwnerId,
        generation: u32,
    ) -> bool {
        let retire_epoch = self.epochs.advance();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(meta) = st.meta.get_mut(page_idx as usize) else {
            return false;
        };
        if meta.owner() != owner
            || meta.generation != generation
            || (meta.flags() & FLAG_SHARED) == 0
        {
            return false;
        }
        if self.epochs.min_active_epoch() > retire_epoch {
            meta.set(OWNER_READY, 0);
            meta.generation = meta.generation.wrapping_add(1);
            st.ready_pages.push(page_idx);
            st.sub_owner_pages(owner, 1);
            st.add_owner_pages(OWNER_READY, 1);
            return true;
        }
        meta.add_flag(FLAG_DRAINING);
        st.draining.push(DrainingPage {
            page_idx,
            generation,
            retire_epoch,
        });
        true
    }

    pub fn acquire(self: &Arc<Self>, owner: OwnerId, num_pages: usize) -> Option<ContiguousRegion> {
        self.alloc_contiguous(owner, num_pages)
    }

    pub fn alloc_contiguous(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
    ) -> Option<ContiguousRegion> {
        if owner <= OWNER_READY || owner > MAX_OWNER_ID || num_pages == 0 {
            return None;
        }
        if let Some(region) = self.try_alloc_contiguous_once(owner, num_pages) {
            return Some(region);
        }
        if self.reclaim_owner(owner, num_pages) > 0 {
            return self.try_alloc_contiguous_once(owner, num_pages);
        }
        None
    }

    fn try_alloc_contiguous_once(
        self: &Arc<Self>,
        owner: OwnerId,
        num_pages: usize,
    ) -> Option<ContiguousRegion> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_valid_owner(owner) {
            return None;
        }
        if let Some(pos) = st
            .top_free_extents
            .iter()
            .position(|&(_, len)| (len as usize) >= num_pages)
        {
            let (start, len) = st.top_free_extents[pos];
            let rem = (len as usize) - num_pages;
            if rem == 0 {
                st.top_free_extents.remove(pos);
            } else {
                st.top_free_extents[pos] = (start + num_pages as u32, rem as u32);
            }
            let generation = mark_contiguous_meta(&mut st.meta, start as usize, num_pages, owner);
            st.add_owner_pages(owner, num_pages as u32);
            return Some(ContiguousRegion::new(
                Arc::clone(self),
                start,
                num_pages as u32,
                owner,
                generation,
            ));
        }

        let avail = st.high_committed.saturating_sub(st.low_committed);
        if avail < num_pages {
            return None;
        }
        let start = st.high_committed - num_pages;
        if !self.commit_range(start, num_pages) {
            return None;
        }
        st.high_committed = start;
        let generation = mark_contiguous_meta(&mut st.meta, start, num_pages, owner);
        st.add_owner_pages(owner, num_pages as u32);
        Some(ContiguousRegion::new(
            Arc::clone(self),
            start as u32,
            num_pages as u32,
            owner,
            generation,
        ))
    }

    pub(super) fn release_contiguous(
        &self,
        start_page: u32,
        num_pages: u32,
        owner: OwnerId,
        generation: u32,
    ) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let start = start_page as usize;
        let count = num_pages as usize;
        if start + count > st.meta.len() {
            return false;
        }
        for idx in start..start + count {
            let meta = &st.meta[idx];
            if meta.owner() != owner
                || meta.generation != generation
                || (meta.flags() & FLAG_CONTIGUOUS) == 0
            {
                return false;
            }
        }
        for idx in start..start + count {
            let meta = &mut st.meta[idx];
            meta.set(OWNER_FREE, 0);
            meta.generation = meta.generation.wrapping_add(1);
        }
        st.sub_owner_pages(owner, num_pages);

        let pos = st
            .top_free_extents
            .binary_search_by_key(&start_page, |&(s, _)| s)
            .unwrap_or_else(|p| p);
        st.top_free_extents.insert(pos, (start_page, num_pages));

        if pos + 1 < st.top_free_extents.len() {
            let (cur_s, cur_l) = st.top_free_extents[pos];
            let (next_s, next_l) = st.top_free_extents[pos + 1];
            if cur_s + cur_l == next_s {
                st.top_free_extents[pos] = (cur_s, cur_l + next_l);
                st.top_free_extents.remove(pos + 1);
            }
        }
        if pos > 0 {
            let (prev_s, prev_l) = st.top_free_extents[pos - 1];
            let (cur_s, cur_l) = st.top_free_extents[pos];
            if prev_s + prev_l == cur_s {
                st.top_free_extents[pos - 1] = (prev_s, prev_l + cur_l);
                st.top_free_extents.remove(pos);
            }
        }
        true
    }
}

fn mark_contiguous_meta(
    meta: &mut [PageMeta],
    start: usize,
    num_pages: usize,
    owner: OwnerId,
) -> u32 {
    let generation = meta[start].generation.wrapping_add(1);
    for m in &mut meta[start..start + num_pages] {
        m.set(owner, FLAG_CONTIGUOUS);
        m.generation = generation;
    }
    generation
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

pub fn alloc_contiguous_or_dedicated(owner: OwnerId, num_pages: usize) -> ContiguousRegion {
    let pages = num_pages.max(1);
    let global = global_memory_arena();
    if let Some(region) = global.alloc_contiguous(owner, pages) {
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
        .alloc_contiguous(dedicated_owner, pages)
        .expect("dedicated MemoryArena contiguous allocation failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn alloc_and_release_pages() {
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

        let mut p = arena.alloc_page_local(io_owner).unwrap();
        p.as_mut_slice()[..4].copy_from_slice(b"veld");
        assert_eq!(&p.as_slice()[..4], b"veld");
        assert_eq!(arena.owner_pages(io_owner), 1);

        assert!(!arena.release_page_with_owner(wrong_owner, p.page_idx(), p.generation()));
        assert_eq!(arena.owner_pages(io_owner), 1);

        drop(p);
        assert_eq!(arena.owner_pages(io_owner), 0);
        assert_eq!(arena.owner_pages(OWNER_READY), committed as u32);
    }

    #[test]
    fn qsbr_epoch_reclaim() {
        let arena = MemoryArena::new(ArenaConfig {
            max_bytes: 2 * 1024 * 1024,
            num_lanes: 2,
            ready_low_watermark_pages: 4,
            commit_stride_pages: 4,
        });
        let cache_owner = arena.register_owner("http_cache");

        let mut sp = arena.alloc_page_shared(cache_owner).unwrap();
        assert_eq!(sp.append(b"hello-cache"), 11);
        let sealed = sp.seal();
        assert_eq!(sealed.as_slice(), b"hello-cache");

        let guard = arena.enter_read_epoch(0);
        drop(sealed);
        assert_eq!(arena.stats().draining_pages, 1);
        assert_eq!(arena.reap_draining(), 0);

        drop(guard);
        assert_eq!(arena.reap_draining(), 1);
        assert_eq!(arena.stats().draining_pages, 0);
        assert_eq!(arena.owner_pages(cache_owner), 0);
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

        let cache_held: Arc<Mutex<Vec<LocalPage>>> = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..PAGES_PER_HUGE_PAGE {
            cache_held
                .lock()
                .unwrap()
                .push(arena.alloc_page_local(cache_owner).unwrap());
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

        assert!(arena.alloc_page_local(other_owner).is_none());
        assert_eq!(shrink_calls.load(Ordering::Relaxed), 0);

        let same_owner = arena.alloc_page_local(cache_owner);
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

        let mut r1 = arena.acquire(owner, 8).unwrap();
        let r2 = arena.acquire(owner, 8).unwrap();
        r1.as_mut_slice()[0] = 0xAA;
        assert_eq!(r1.len_bytes(), 8 * PAGE_SIZE);
        assert_eq!(arena.owner_pages(owner), 16);

        drop(r1);
        drop(r2);
        assert_eq!(arena.owner_pages(owner), 0);
        assert_eq!(arena.stats().top_free_pages, 16);

        let r3 = arena.acquire(owner, 16).unwrap();
        assert_eq!(r3.num_pages(), 16);
        assert_eq!(arena.stats().top_free_pages, 0);
    }
}
