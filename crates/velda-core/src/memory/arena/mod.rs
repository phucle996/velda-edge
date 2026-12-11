mod alloc;
mod epoch;
mod reclaim;
mod vmem;

#[cfg(test)]
mod tests;

use std::ptr::NonNull;
use std::sync::{Arc, Mutex, OnceLock};

use super::page::ArenaRegion;
pub use epoch::{LaneEpochs, ReadEpochGuard};
use vmem::{VirtualBacking, release_virtual_backing, reserve_virtual_backing};

pub const PAGE_SIZE: usize = 4096;
pub const HUGE_PAGE_SIZE: usize = 2 * 1024 * 1024;
pub const GIGANTIC_PAGE_SIZE: usize = 1024 * 1024 * 1024;
pub const PAGES_PER_HUGE_PAGE: usize = HUGE_PAGE_SIZE / PAGE_SIZE;

#[cfg(target_pointer_width = "64")]
pub const MAX_ARENA_BYTES: usize = (u32::MAX as usize / PAGES_PER_HUGE_PAGE) * HUGE_PAGE_SIZE;
#[cfg(not(target_pointer_width = "64"))]
pub const MAX_ARENA_BYTES: usize = ((isize::MAX as usize / 2) / HUGE_PAGE_SIZE) * HUGE_PAGE_SIZE;

pub type OwnerId = u32;

pub const OWNER_FREE: OwnerId = 0;
pub const OWNER_READY: OwnerId = 1;
pub const MAX_OWNER_ID: OwnerId = 0x00FF_FFFF;

const OWNER_MASK: u32 = MAX_OWNER_ID;
const FLAGS_SHIFT: u32 = 24;

pub const FLAG_LOCAL: u8 = 0;
pub const FLAG_SHARED: u8 = 1 << 0;
pub(super) const FLAG_DRAINING: u8 = 1 << 1;
pub(super) const FLAG_CONTIGUOUS: u8 = 1 << 2;
pub const FLAG_DEMAND_ZERO: u8 = 1 << 3;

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
    pub(super) fn set(&mut self, owner: OwnerId, flags: u8) {
        debug_assert!(owner <= MAX_OWNER_ID);
        self.owner_and_flags = (owner & OWNER_MASK) | ((flags as u32) << FLAGS_SHIFT);
    }

    #[inline(always)]
    pub(super) fn add_flag(&mut self, flag: u8) {
        self.owner_and_flags |= (flag as u32) << FLAGS_SHIFT;
    }
}

pub type ShrinkerFn = Arc<dyn Fn(usize) -> usize + Send + Sync>;

pub(super) struct ShrinkerEntry {
    pub(super) owner: OwnerId,
    pub(super) callback: ShrinkerFn,
}

struct OwnerRecord {
    label: &'static str,
    pages: u32,
}

#[derive(Clone, Copy)]
pub(super) struct DrainingExtent {
    pub(super) start_page: u32,
    pub(super) num_pages: u32,
    pub(super) generation: u32,
    pub(super) retire_epoch: u64,
}

#[derive(Debug, Clone, Copy)]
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

pub(super) struct ArenaState {
    pub(super) meta: Box<[PageMeta]>,
    owners: Vec<OwnerRecord>,
    pub(super) low_committed: usize,
    pub(super) high_committed: usize,
    pub(super) ready_pages: Vec<u32>,
    pub(super) draining: Vec<DrainingExtent>,
    pub(super) top_free_extents: Vec<(u32, u32)>,
    pub(super) uncommitted_ready: Vec<(u32, u32)>,
    pub(super) top_uncommitted_extents: Vec<(u32, u32)>,
    pub(super) low_shrink_since_sec: u64,
    pub(super) low_min_free_pages: usize,
    pub(super) top_free_pages: usize,
    pub(super) top_shrink_since_sec: u64,
    pub(super) top_min_free_pages: usize,
}

impl ArenaState {
    #[inline(always)]
    pub(super) fn is_valid_owner(&self, owner: OwnerId) -> bool {
        owner > OWNER_READY && (owner as usize) < self.owners.len()
    }

    #[inline(always)]
    pub(super) fn add_owner_pages(&mut self, owner: OwnerId, delta: u32) {
        if let Some(rec) = self.owners.get_mut(owner as usize) {
            rec.pages = rec.pages.saturating_add(delta);
        }
    }

    #[inline(always)]
    pub(super) fn sub_owner_pages(&mut self, owner: OwnerId, delta: u32) {
        if let Some(rec) = self.owners.get_mut(owner as usize) {
            rec.pages = rec.pages.saturating_sub(delta);
        }
    }
}

pub struct MemoryArena {
    pub(super) base: NonNull<u8>,
    backing: VirtualBacking,
    pub(super) total_pages: usize,
    pub(super) ready_low_watermark: usize,
    pub(super) commit_stride_pages: usize,
    pub(super) epochs: LaneEpochs,
    pub(super) state: Mutex<ArenaState>,
    pub(super) shrinkers: Mutex<Vec<ShrinkerEntry>>,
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
        release_virtual_backing(self.base, &self.backing);
    }
}

fn align_up(value: usize, align: usize) -> usize {
    (value.saturating_add(align - 1)) & !(align - 1)
}

impl MemoryArena {
    pub fn new(config: ArenaConfig) -> Arc<Self> {
        let clamped_bytes = config.max_bytes.clamp(HUGE_PAGE_SIZE, MAX_ARENA_BYTES);
        let reserved_bytes = align_up(clamped_bytes, HUGE_PAGE_SIZE).min(MAX_ARENA_BYTES);
        let total_pages = reserved_bytes / PAGE_SIZE;

        let (base, backing) = reserve_virtual_backing(reserved_bytes);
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
