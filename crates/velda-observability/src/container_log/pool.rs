use std::cell::UnsafeCell;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, OwnerId, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

use super::format::ContainerLogEntryIter;

pub const CONTAINER_LOG_SUBPOOL_BATCHES: usize = 64;
pub const CONTAINER_LOG_DEFAULT_BATCH_BYTES: usize = 64 * 1024;
const CONTAINER_LOG_MIN_SUBPOOLS: usize = 1;
const CONTAINER_LOG_MAX_SUBPOOLS: usize = 64;

#[repr(C, align(64))]
struct AlignedBitmap(AtomicU64);

#[repr(C, align(64))]
pub(crate) struct ContainerLogBatchSlot {
    pub(crate) bytes_ptr: *mut u8,
    pub(crate) leases: AtomicU32,
    pub(crate) bytes_cap: u32,
    bytes_len: UnsafeCell<u32>,
    entry_count: UnsafeCell<u32>,
    _pad: [u8; 40],
}

const _: () = assert!(std::mem::size_of::<ContainerLogBatchSlot>() == 64);
const _: () = assert!(std::mem::align_of::<ContainerLogBatchSlot>() == 64);

// SAFETY: Exclusive write ownership is held by the producer owning the bitmap bit; readers share
// immutable slices until the final `leases.fetch_sub(1, AcqRel)` releases the slot bit.
unsafe impl Send for ContainerLogBatchSlot {}
// SAFETY: Synchronized via `SubPool` bitmap bit acquisition and `leases` ref-counting.
unsafe impl Sync for ContainerLogBatchSlot {}

impl ContainerLogBatchSlot {
    fn new(bytes_ptr: *mut u8, bytes_cap: usize) -> Self {
        Self {
            bytes_ptr,
            leases: AtomicU32::new(0),
            bytes_cap: bytes_cap as u32,
            bytes_len: UnsafeCell::new(0),
            entry_count: UnsafeCell::new(0),
            _pad: [0u8; 40],
        }
    }

    #[inline]
    pub(crate) unsafe fn set_written(&self, len: usize, entries: u32) {
        debug_assert!(len <= self.bytes_cap as usize);
        // SAFETY: Caller owns the slot exclusively before publishing leases.
        unsafe {
            *self.bytes_len.get() = len as u32;
            *self.entry_count.get() = entries;
        }
    }

    #[inline]
    pub(crate) unsafe fn bytes_slice(&self) -> &[u8] {
        // SAFETY: First `bytes_len` bytes were initialized before leases were published.
        unsafe { std::slice::from_raw_parts(self.bytes_ptr, *self.bytes_len.get() as usize) }
    }
}

struct SubPool {
    free_bitmap: AlignedBitmap,
    slots: Box<[ContainerLogBatchSlot]>,
    _region: ArenaRegion,
}

impl SubPool {
    fn new(owner: OwnerId, batch_bytes: usize) -> Self {
        let total_bytes = CONTAINER_LOG_SUBPOOL_BATCHES * batch_bytes;
        let num_pages = total_bytes.div_ceil(PAGE_SIZE);
        let mut region = acquire_or_dedicated(owner, num_pages, FLAG_LOCAL);
        let base_ptr = region.as_mut_ptr();

        let mut slots = Vec::with_capacity(CONTAINER_LOG_SUBPOOL_BATCHES);
        for i in 0..CONTAINER_LOG_SUBPOOL_BATCHES {
            // SAFETY: `i * batch_bytes < total_bytes <= region.len()`.
            let ptr = unsafe { base_ptr.add(i * batch_bytes) };
            slots.push(ContainerLogBatchSlot::new(ptr, batch_bytes));
        }

        Self {
            free_bitmap: AlignedBitmap(AtomicU64::new(u64::MAX)),
            slots: slots.into_boxed_slice(),
            _region: region,
        }
    }

    #[inline]
    fn try_acquire(&self) -> Option<u8> {
        let mut cur = self.free_bitmap.0.load(Ordering::Acquire);
        loop {
            if cur == 0 {
                return None;
            }
            let bit = cur.trailing_zeros() as u8;
            let next = cur & !(1u64 << bit);
            match self.free_bitmap.0.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(bit),
                Err(observed) => cur = observed,
            }
        }
    }

    #[inline]
    fn release(&self, bit: u8) {
        self.free_bitmap.0.fetch_or(1u64 << bit, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ContainerLogSlotToken {
    pub(crate) subpool_idx: usize,
    pub(crate) slot_bit: u8,
}

pub struct ContainerLogBatchPool {
    subpools: Box<[SubPool]>,
    subpool_mask: usize,
    pool_exhausted: AtomicU64,
}

impl ContainerLogBatchPool {
    pub fn for_cores(cores: usize, batch_bytes: usize) -> Arc<Self> {
        let subpool_count = cores
            .clamp(CONTAINER_LOG_MIN_SUBPOOLS, CONTAINER_LOG_MAX_SUBPOOLS)
            .next_power_of_two()
            .min(CONTAINER_LOG_MAX_SUBPOOLS);
        let owner = register_global_owner("container_log_batch_pool");
        let aligned_bytes = batch_bytes.max(PAGE_SIZE).next_multiple_of(PAGE_SIZE);
        let mut subpools = Vec::with_capacity(subpool_count);
        for _ in 0..subpool_count {
            subpools.push(SubPool::new(owner, aligned_bytes));
        }
        Arc::new(Self {
            subpools: subpools.into_boxed_slice(),
            subpool_mask: subpool_count - 1,
            pool_exhausted: AtomicU64::new(0),
        })
    }

    #[inline]
    pub fn total_slots(&self) -> usize {
        self.subpools.len() * CONTAINER_LOG_SUBPOOL_BATCHES
    }

    #[inline]
    pub fn pool_exhausted_total(&self) -> u64 {
        self.pool_exhausted.load(Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn acquire_slot_for_lane(&self, lane: usize) -> Option<ContainerLogSlotToken> {
        let count = self.subpools.len();
        let start = lane & self.subpool_mask;
        for offset in 0..count {
            let idx = (start + offset) & self.subpool_mask;
            if let Some(bit) = self.subpools[idx].try_acquire() {
                return Some(ContainerLogSlotToken {
                    subpool_idx: idx,
                    slot_bit: bit,
                });
            }
        }
        self.pool_exhausted.fetch_add(1, Ordering::Relaxed);
        None
    }

    #[inline]
    pub(crate) fn slot(&self, subpool_idx: usize, slot_bit: u8) -> &ContainerLogBatchSlot {
        &self.subpools[subpool_idx].slots[slot_bit as usize]
    }

    #[inline]
    pub(crate) fn release_slot(&self, subpool_idx: usize, slot_bit: u8) {
        self.subpools[subpool_idx].release(slot_bit);
    }
}

pub struct PooledContainerLogBatch {
    pool: Arc<ContainerLogBatchPool>,
    token: ContainerLogSlotToken,
    ptr: *const u8,
    len: usize,
    entries: u32,
}

// SAFETY: Pooled byte slice is immutable across all live lease holders until final drop.
unsafe impl Send for PooledContainerLogBatch {}
// SAFETY: Shared read-only references are safe across threads.
unsafe impl Sync for PooledContainerLogBatch {}

impl Clone for PooledContainerLogBatch {
    fn clone(&self) -> Self {
        let slot = self.pool.slot(self.token.subpool_idx, self.token.slot_bit);
        slot.leases.fetch_add(1, Ordering::Relaxed);
        Self {
            pool: Arc::clone(&self.pool),
            token: self.token,
            ptr: self.ptr,
            len: self.len,
            entries: self.entries,
        }
    }
}

impl Drop for PooledContainerLogBatch {
    fn drop(&mut self) {
        let slot = self.pool.slot(self.token.subpool_idx, self.token.slot_bit);
        if slot.leases.fetch_sub(1, Ordering::AcqRel) == 1 {
            // SAFETY: Last lease dropped; reset metadata before returning slot to free bitmap.
            unsafe {
                slot.set_written(0, 0);
            }
            self.pool
                .release_slot(self.token.subpool_idx, self.token.slot_bit);
        }
    }
}

#[derive(Clone)]
pub enum ContainerLogBatch {
    Pooled(PooledContainerLogBatch),
    Heap { bytes: Arc<[u8]>, entries: u32 },
}

impl ContainerLogBatch {
    pub(crate) fn from_pooled(
        token: ContainerLogSlotToken,
        slice: &[u8],
        entries: u32,
        pool: Arc<ContainerLogBatchPool>,
    ) -> Self {
        Self::Pooled(PooledContainerLogBatch {
            pool,
            token,
            ptr: slice.as_ptr(),
            len: slice.len(),
            entries,
        })
    }

    pub fn from_arc(bytes: Arc<[u8]>, entries: u32) -> Self {
        Self::Heap { bytes, entries }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Pooled(p) => {
                // SAFETY: `p.ptr` points into `p.pool`'s live ArenaRegion for `p.len` bytes.
                unsafe { std::slice::from_raw_parts(p.ptr, p.len) }
            }
            Self::Heap { bytes, .. } => bytes,
        }
    }

    #[inline]
    pub fn entry_count(&self) -> u32 {
        match self {
            Self::Pooled(p) => p.entries,
            Self::Heap { entries, .. } => *entries,
        }
    }

    #[inline]
    pub fn entries(&self) -> ContainerLogEntryIter<'_> {
        ContainerLogEntryIter::new(self.as_bytes())
    }
}

impl Deref for ContainerLogBatch {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_bytes()
    }
}
