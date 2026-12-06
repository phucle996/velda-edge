use std::cell::UnsafeCell;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, OwnerId, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

use super::record::{TelemetryBatchSummary, TelemetryRecord};

const _: () = assert!(!std::mem::needs_drop::<TelemetryRecord>());

pub const SUBPOOL_BATCHES: usize = 64;

pub const MIN_SUBPOOLS: usize = 1;

pub const MAX_SUBPOOLS: usize = 64;

pub const DEFAULT_BATCH_CAPACITY: usize = 512;

pub const SINGLE_CORE_FLOOR_BATCH_CAPACITY: usize = 1024;

pub const MIN_BATCH_CAPACITY: usize = 256;

const POOL_RAM_FRACTION_DIVISOR: usize = 16;
const MIN_RAM_BUDGET_BYTES: usize = 16 * 1024 * 1024;
const RECORD_BYTES: usize = std::mem::size_of::<TelemetryRecord>();

#[repr(C, align(64))]
struct AlignedBitmap(AtomicU64);

#[repr(C, align(64))]
pub(crate) struct TelemetryBatchSlot {
    pub(crate) records_ptr: *mut TelemetryRecord,
    first_ts_ns: UnsafeCell<u64>,
    last_ts_ns: UnsafeCell<u64>,
    pub(crate) leases: AtomicU32,
    pub(crate) records_cap: u32,
    records_len: UnsafeCell<u32>,
    error_count: UnsafeCell<u32>,
    payload_bytes: UnsafeCell<u32>,
    url_bytes_sum: UnsafeCell<u32>,
    flags: UnsafeCell<u8>,
}

const _: () = assert!(std::mem::size_of::<TelemetryBatchSlot>() == 64);
const _: () = assert!(std::mem::align_of::<TelemetryBatchSlot>() == 64);

// SAFETY: Slot access is exclusively owned by the producer acquiring its bitmap bit, then shared
// read-only across lease holders until the last `leases` fetch_sub(1, AcqRel) releases the bit.
unsafe impl Send for TelemetryBatchSlot {}
// SAFETY: Concurrent access is synchronized by the owning `SubPool` bitmap and `leases` atomic.
unsafe impl Sync for TelemetryBatchSlot {}

impl TelemetryBatchSlot {
    fn new(records_ptr: *mut TelemetryRecord, batch_capacity: usize) -> Self {
        Self {
            records_ptr,
            first_ts_ns: UnsafeCell::new(0),
            last_ts_ns: UnsafeCell::new(0),
            leases: AtomicU32::new(0),
            records_cap: batch_capacity as u32,
            records_len: UnsafeCell::new(0),
            error_count: UnsafeCell::new(0),
            payload_bytes: UnsafeCell::new(0),
            url_bytes_sum: UnsafeCell::new(0),
            flags: UnsafeCell::new(0),
        }
    }

    #[inline]
    pub(crate) unsafe fn set_len(&self, len: usize) {
        debug_assert!(len <= self.records_cap as usize);
        // SAFETY: Caller holds exclusive ownership (producer or final lease Drop).
        unsafe {
            *self.records_len.get() = len as u32;
        }
    }

    #[inline]
    pub(crate) unsafe fn records_slice(&self) -> &[TelemetryRecord] {
        // SAFETY: First `records_len` records were initialized by producer before publishing leases.
        unsafe { std::slice::from_raw_parts(self.records_ptr, *self.records_len.get() as usize) }
    }

    #[inline]
    pub(crate) unsafe fn write_summary(&self, summary: TelemetryBatchSummary) {
        // SAFETY: Caller holds exclusive producer ownership of this slot prior to publishing leases.
        unsafe {
            *self.first_ts_ns.get() = summary.first_ts_ns;
            *self.last_ts_ns.get() = summary.last_ts_ns;
            *self.error_count.get() = summary.error_count;
            *self.payload_bytes.get() = summary.payload_bytes;
            *self.url_bytes_sum.get() = summary.url_bytes_sum;
            *self.flags.get() = summary.flags;
        }
    }

    #[inline]
    pub(crate) unsafe fn read_summary(&self) -> TelemetryBatchSummary {
        // SAFETY: Caller holds an active lease; summary fields are immutable until all leases drop.
        unsafe {
            TelemetryBatchSummary {
                first_ts_ns: *self.first_ts_ns.get(),
                last_ts_ns: *self.last_ts_ns.get(),
                error_count: *self.error_count.get(),
                payload_bytes: *self.payload_bytes.get(),
                url_bytes_sum: *self.url_bytes_sum.get(),
                flags: *self.flags.get(),
            }
        }
    }
}

struct SubPool {
    bitmap: AlignedBitmap,
    _region: ArenaRegion,
    slots: Box<[TelemetryBatchSlot]>,
}

// SAFETY: `SubPool` owns `_region` and `TelemetryBatchSlot`s whose mutable access is gated by atomic `bitmap`.
unsafe impl Send for SubPool {}
// SAFETY: Slot acquisition and release synchronize via Acquire/Release CAS and fetch_and on `bitmap`.
unsafe impl Sync for SubPool {}

impl SubPool {
    fn new(owner: OwnerId, batch_capacity: usize) -> Self {
        let total_records = SUBPOOL_BATCHES * batch_capacity;
        let total_bytes = total_records * RECORD_BYTES;
        let num_pages = total_bytes.div_ceil(PAGE_SIZE).max(1);
        let mut region = acquire_or_dedicated(owner, num_pages, FLAG_LOCAL);
        let base_ptr = region.as_mut_ptr().cast::<TelemetryRecord>();
        debug_assert!((base_ptr as usize) & 63 == 0);

        let mut slots = Vec::with_capacity(SUBPOOL_BATCHES);
        for i in 0..SUBPOOL_BATCHES {
            // SAFETY: `i * batch_capacity + batch_capacity <= total_records` within `region`.
            let slot_ptr = unsafe { base_ptr.add(i * batch_capacity) };
            slots.push(TelemetryBatchSlot::new(slot_ptr, batch_capacity));
        }
        Self {
            bitmap: AlignedBitmap(AtomicU64::new(0)),
            _region: region,
            slots: slots.into_boxed_slice(),
        }
    }

    #[inline]
    fn try_acquire(&self, subpool_idx: u16) -> Option<AcquiredSlot> {
        let mut cur = self.bitmap.0.load(Ordering::Relaxed);
        loop {
            let free_mask = !cur;
            if free_mask == 0 {
                return None;
            }
            let bit = free_mask.trailing_zeros() as usize;
            let next = cur | (1u64 << bit);
            match self.bitmap.0.compare_exchange_weak(
                cur,
                next,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(AcquiredSlot {
                        subpool_idx,
                        slot_bit: bit as u8,
                    });
                }
                Err(observed) => cur = observed,
            }
        }
    }

    #[inline]
    fn release_bit(&self, slot_bit: u8) {
        self.bitmap
            .0
            .fetch_and(!(1u64 << slot_bit), Ordering::Release);
    }

    #[inline]
    fn available_count(&self) -> usize {
        (!self.bitmap.0.load(Ordering::Relaxed)).count_ones() as usize
    }

    #[inline]
    fn raw_bitmap(&self) -> u64 {
        self.bitmap.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AcquiredSlot {
    pub(crate) subpool_idx: u16,
    pub(crate) slot_bit: u8,
}

pub const fn compute_telemetry_pool_geometry(cores: usize, memory_bytes: usize) -> (usize, usize) {
    let target_subpools = if cores < MIN_SUBPOOLS {
        MIN_SUBPOOLS
    } else if cores > MAX_SUBPOOLS {
        MAX_SUBPOOLS
    } else {
        cores
    };

    let nominal_batch_cap = if target_subpools == 1 {
        SINGLE_CORE_FLOOR_BATCH_CAPACITY
    } else {
        DEFAULT_BATCH_CAPACITY
    };

    if memory_bytes == 0 {
        return (target_subpools, nominal_batch_cap);
    }

    let raw_budget = memory_bytes / POOL_RAM_FRACTION_DIVISOR;
    let budget = if raw_budget < MIN_RAM_BUDGET_BYTES {
        MIN_RAM_BUDGET_BYTES
    } else {
        raw_budget
    };

    let bytes_per_subpool_nominal = SUBPOOL_BATCHES * nominal_batch_cap * RECORD_BYTES;
    if target_subpools * bytes_per_subpool_nominal <= budget {
        return (target_subpools, nominal_batch_cap);
    }

    let bytes_per_subpool_default = SUBPOOL_BATCHES * DEFAULT_BATCH_CAPACITY * RECORD_BYTES;
    if target_subpools * bytes_per_subpool_default <= budget {
        return (target_subpools, DEFAULT_BATCH_CAPACITY);
    }

    let bytes_per_subpool_min = SUBPOOL_BATCHES * MIN_BATCH_CAPACITY * RECORD_BYTES;
    if target_subpools * bytes_per_subpool_min <= budget {
        return (target_subpools, MIN_BATCH_CAPACITY);
    }

    let max_subpools = budget / bytes_per_subpool_min;
    let clamped = if max_subpools < MIN_SUBPOOLS {
        MIN_SUBPOOLS
    } else if max_subpools > target_subpools {
        target_subpools
    } else {
        max_subpools
    };
    (clamped, MIN_BATCH_CAPACITY)
}

pub struct TelemetryBatchPool {
    sub_pools: Box<[SubPool]>,
    pub batch_capacity: usize,
}

// SAFETY: All fields are `Send` (`SubPool` is `Send + Sync`, `usize` is `Copy`).
unsafe impl Send for TelemetryBatchPool {}
// SAFETY: `sub_pools` is immutable after construction and each `SubPool` is `Sync`.
unsafe impl Sync for TelemetryBatchPool {}

impl TelemetryBatchPool {
    pub fn for_hardware(cores: usize, memory_bytes: usize) -> Arc<Self> {
        let (subpool_count, batch_capacity) = compute_telemetry_pool_geometry(cores, memory_bytes);
        Self::with_subpools(subpool_count, batch_capacity)
    }

    pub fn with_subpools(subpool_count: usize, batch_capacity: usize) -> Arc<Self> {
        let count = subpool_count.max(1);
        let cap = batch_capacity.max(64);
        let owner = register_global_owner("telemetry_batch_pool");
        let mut sub_pools = Vec::with_capacity(count);
        for _ in 0..count {
            sub_pools.push(SubPool::new(owner, cap));
        }
        Arc::new(Self {
            sub_pools: sub_pools.into_boxed_slice(),
            batch_capacity: cap,
        })
    }

    #[inline]
    pub fn total_slots(&self) -> usize {
        self.sub_pools.len() * SUBPOOL_BATCHES
    }

    #[inline]
    pub fn subpool_count(&self) -> usize {
        self.sub_pools.len()
    }

    #[inline]
    pub(crate) fn acquire_slot_for_lane(&self, lane: usize) -> Option<AcquiredSlot> {
        let idx = lane % self.sub_pools.len();
        self.sub_pools[idx].try_acquire(idx as u16)
    }

    #[inline(always)]
    pub(crate) fn slot(&self, subpool_idx: u16, slot_bit: u8) -> &TelemetryBatchSlot {
        &self.sub_pools[subpool_idx as usize].slots[slot_bit as usize]
    }

    #[inline]
    pub(crate) fn release_slot(&self, subpool_idx: u16, slot_bit: u8) {
        self.sub_pools[subpool_idx as usize].release_bit(slot_bit);
    }

    pub fn available_count(&self) -> usize {
        self.sub_pools.iter().map(SubPool::available_count).sum()
    }

    pub fn subpool_bitmap(&self, subpool_idx: usize) -> Option<u64> {
        self.sub_pools.get(subpool_idx).map(SubPool::raw_bitmap)
    }
}

pub struct PooledTelemetryBatch {
    subpool_idx: u16,
    slot_bit: u8,
    ptr: *const [TelemetryRecord],
    pool: Arc<TelemetryBatchPool>,
}

// SAFETY: `ptr` points into an immutable slice owned by `pool`'s leased `TelemetryBatchSlot`
// for as long as `leases > 0`; `Arc<TelemetryBatchPool>` keeps the backing storage alive.
unsafe impl Send for PooledTelemetryBatch {}
// SAFETY: Leased `TelemetryRecord` slices are strictly read-only until the final lease drops.
unsafe impl Sync for PooledTelemetryBatch {}

impl PooledTelemetryBatch {
    #[inline]
    pub fn lease_count(&self) -> usize {
        self.pool
            .slot(self.subpool_idx, self.slot_bit)
            .leases
            .load(Ordering::Acquire) as usize
    }

    #[inline]
    pub fn summary(&self) -> TelemetryBatchSummary {
        // SAFETY: `self` holds an active lease so the slot's summary is initialized and immutable.
        unsafe {
            self.pool
                .slot(self.subpool_idx, self.slot_bit)
                .read_summary()
        }
    }
}

impl Clone for PooledTelemetryBatch {
    fn clone(&self) -> Self {
        self.pool
            .slot(self.subpool_idx, self.slot_bit)
            .leases
            .fetch_add(1, Ordering::Relaxed);
        Self {
            subpool_idx: self.subpool_idx,
            slot_bit: self.slot_bit,
            ptr: self.ptr,
            pool: Arc::clone(&self.pool),
        }
    }
}

impl Drop for PooledTelemetryBatch {
    fn drop(&mut self) {
        let slot = self.pool.slot(self.subpool_idx, self.slot_bit);
        if slot.leases.fetch_sub(1, Ordering::AcqRel) == 1 {
            // SAFETY: AcqRel fetch_sub returning 1 guarantees we are the sole remaining lease holder.
            unsafe {
                slot.set_len(0);
            }
            self.pool.release_slot(self.subpool_idx, self.slot_bit);
        }
    }
}

pub enum TelemetryBatch {
    Pooled(PooledTelemetryBatch),
    Arc(Arc<[TelemetryRecord]>, TelemetryBatchSummary),
}

impl Clone for TelemetryBatch {
    fn clone(&self) -> Self {
        match self {
            Self::Pooled(p) => Self::Pooled(p.clone()),
            Self::Arc(a, s) => Self::Arc(Arc::clone(a), *s),
        }
    }
}

impl TelemetryBatch {
    #[inline]
    pub(crate) fn from_pooled(
        token: AcquiredSlot,
        slice: &[TelemetryRecord],
        pool: Arc<TelemetryBatchPool>,
    ) -> Self {
        Self::Pooled(PooledTelemetryBatch {
            subpool_idx: token.subpool_idx,
            slot_bit: token.slot_bit,
            ptr: slice as *const [TelemetryRecord],
            pool,
        })
    }

    #[inline]
    pub(crate) fn from_arc_with_summary(
        arc: Arc<[TelemetryRecord]>,
        summary: TelemetryBatchSummary,
    ) -> Self {
        Self::Arc(arc, summary)
    }

    #[inline]
    pub fn from_arc(arc: Arc<[TelemetryRecord]>) -> Self {
        let summary = TelemetryBatchSummary::from_slice(&arc);
        Self::Arc(arc, summary)
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[TelemetryRecord] {
        match self {
            // SAFETY: `p` holds an active lease keeping `p.ptr` valid and immutable.
            Self::Pooled(p) => unsafe { &*p.ptr },
            Self::Arc(a, _) => a.as_ref(),
        }
    }

    #[inline]
    pub fn summary(&self) -> TelemetryBatchSummary {
        match self {
            Self::Pooled(p) => p.summary(),
            Self::Arc(_, s) => *s,
        }
    }

    #[inline]
    pub fn lease_count(&self) -> usize {
        match self {
            Self::Pooled(p) => p.lease_count(),
            Self::Arc(a, _) => Arc::strong_count(a),
        }
    }
}

impl Deref for TelemetryBatch {
    type Target = [TelemetryRecord];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl AsRef<[TelemetryRecord]> for TelemetryBatch {
    #[inline(always)]
    fn as_ref(&self) -> &[TelemetryRecord] {
        self.as_slice()
    }
}
