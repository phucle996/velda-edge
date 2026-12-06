use std::cell::UnsafeCell;
use std::mem::{align_of, size_of};
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use velda_core::clock::coarse_millis;
use velda_core::memory::{
    ContiguousRegion, OwnerId, PAGE_SIZE, alloc_contiguous_or_dedicated, register_global_owner,
};

use crate::config::{MAX_CONNS_PER_BUCKET, optimal_shard_count};
use crate::resource::PoolableResource;
use crate::slab::PageAlignedSlab;

thread_local! {
    static THREAD_LANE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

static LANE_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[inline]
pub fn set_current_thread_lane(lane: usize) {
    THREAD_LANE.with(|cell| cell.set(Some(lane)));
}

#[inline]
pub fn current_thread_lane() -> usize {
    THREAD_LANE.with(|cell| match cell.get() {
        Some(lane) => lane,
        None => {
            let lane = LANE_COUNTER.fetch_add(1, Ordering::Relaxed);
            cell.set(Some(lane));
            lane
        }
    })
}

#[repr(align(64))]
struct LaneMetrics {
    hits: AtomicU64,
    misses: AtomicU64,
    releases: AtomicU64,
    evictions: AtomicU64,
}

impl Default for LaneMetrics {
    fn default() -> Self {
        Self {
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            releases: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
        }
    }
}

struct ConnBlock<R> {
    slots: [Option<R>; MAX_CONNS_PER_BUCKET],
}

struct SubPoolPage<R> {
    _region: ContiguousRegion,
    ptr: NonNull<ConnBlock<R>>,
}

// SAFETY: `SubPoolPage<R>` uniquely owns its backing `ContiguousRegion` and contained `R` values.
unsafe impl<R: Send> Send for SubPoolPage<R> {}
// SAFETY: Shared references only expose immutable access to `ConnBlock<R>`.
unsafe impl<R: Sync> Sync for SubPoolPage<R> {}

impl<R> SubPoolPage<R> {
    fn new(owner: OwnerId) -> Self {
        assert!(align_of::<ConnBlock<R>>() <= PAGE_SIZE);
        let num_pages = size_of::<ConnBlock<R>>().div_ceil(PAGE_SIZE).max(1);
        let mut region = alloc_contiguous_or_dedicated(owner, num_pages);
        let ptr = NonNull::new(region.as_mut_ptr().cast::<ConnBlock<R>>())
            .expect("MemoryArena ContiguousRegion returned null");
        // SAFETY: `region` is page-aligned (`PAGE_SIZE >= align_of::<ConnBlock<R>>()`), large enough, and uniquely owned.
        unsafe {
            let slots_ptr = std::ptr::addr_of_mut!((*ptr.as_ptr()).slots).cast::<Option<R>>();
            for i in 0..MAX_CONNS_PER_BUCKET {
                slots_ptr.add(i).write(None);
            }
        }
        Self {
            _region: region,
            ptr,
        }
    }

    #[inline(always)]
    fn slots_mut(&mut self) -> &mut [Option<R>; MAX_CONNS_PER_BUCKET] {
        // SAFETY: `&mut self` guarantees exclusive access to the initialized `ConnBlock<R>`.
        unsafe { &mut self.ptr.as_mut().slots }
    }
}

impl<R> Drop for SubPoolPage<R> {
    fn drop(&mut self) {
        // SAFETY: `ptr` points to an initialized `ConnBlock<R>` owned exclusively until `_region` drops.
        unsafe {
            std::ptr::drop_in_place(self.ptr.as_ptr());
        }
    }
}

struct KeyBucket<R> {
    ready_mask: u64,
    empty_since_ms: u64,
    page: Option<SubPoolPage<R>>,
    max_idle: u8,
}

pub struct CoreTable<K, R> {
    owner: OwnerId,
    keys: PageAlignedSlab<K>,
    buckets: PageAlignedSlab<KeyBucket<R>>,
    total_idle: usize,
}

impl<K: Eq, R: PoolableResource> CoreTable<K, R> {
    pub fn new() -> Self {
        Self::with_owner(register_global_owner("conn_pool:lane"))
    }

    pub fn with_owner(owner: OwnerId) -> Self {
        Self {
            owner,
            keys: PageAlignedSlab::with_pages_and_owner(1, owner),
            buckets: PageAlignedSlab::with_pages_and_owner(1, owner),
            total_idle: 0,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[inline]
    pub fn total_idle(&self) -> usize {
        self.total_idle
    }

    #[inline]
    fn find_index(&self, key: &K) -> Option<usize> {
        self.keys.as_slice().iter().position(|k| k == key)
    }

    #[inline]
    pub fn contains_key(&self, key: &K) -> bool {
        self.find_index(key).is_some()
    }

    #[inline]
    pub fn idle_for_key(&self, key: &K) -> usize {
        self.find_index(key).map_or(0, |idx| {
            self.buckets.as_slice()[idx].ready_mask.count_ones() as usize
        })
    }

    pub fn ensure_key(&mut self, key: K, max_idle: usize) -> bool {
        if self.find_index(&key).is_some() {
            return false;
        }
        self.keys.push(key);
        self.buckets.push(KeyBucket {
            ready_mask: 0,
            empty_since_ms: coarse_millis(),
            page: None,
            max_idle: max_idle.clamp(1, MAX_CONNS_PER_BUCKET) as u8,
        });
        true
    }

    #[inline]
    fn get_or_insert_bucket(&mut self, key: K, max_idle: usize) -> usize {
        if let Some(idx) = self.find_index(&key) {
            return idx;
        }
        let idx = self.keys.len();
        self.keys.push(key);
        self.buckets.push(KeyBucket {
            ready_mask: 0,
            empty_since_ms: coarse_millis(),
            page: None,
            max_idle: max_idle.clamp(1, MAX_CONNS_PER_BUCKET) as u8,
        });
        idx
    }

    #[inline]
    pub fn push_warm(&mut self, key: K, max_idle: usize, resource: R) -> bool {
        let bucket_idx = self.get_or_insert_bucket(key, max_idle);
        let owner = self.owner;
        let bucket = &mut self.buckets.as_mut_slice()[bucket_idx];
        let slots = bucket
            .page
            .get_or_insert_with(|| SubPoolPage::new(owner))
            .slots_mut();

        let mut evicted_oldest = false;
        if bucket.ready_mask.count_ones() as u8 >= bucket.max_idle && bucket.ready_mask != 0 {
            let mut m = bucket.ready_mask;
            let mut evict_idx = m.trailing_zeros() as usize;
            let mut oldest_ms = slots[evict_idx]
                .as_ref()
                .map_or_else(coarse_millis, PoolableResource::last_used_at_ms);
            m &= m - 1;
            while m != 0 {
                let idx = m.trailing_zeros() as usize;
                m &= m - 1;
                if let Some(res) = slots[idx].as_ref()
                    && res.last_used_at_ms() < oldest_ms
                {
                    oldest_ms = res.last_used_at_ms();
                    evict_idx = idx;
                }
            }
            bucket.ready_mask &= !(1u64 << evict_idx);
            self.total_idle -= 1;
            if let Some(mut oldest) = slots[evict_idx].take() {
                oldest.close();
            }
            evicted_oldest = true;
        }

        let free_mask = !bucket.ready_mask;
        debug_assert!(free_mask != 0);
        let slot_idx = free_mask.trailing_zeros() as usize;
        slots[slot_idx] = Some(resource);
        bucket.ready_mask |= 1u64 << slot_idx;
        bucket.empty_since_ms = 0;
        self.total_idle += 1;
        evicted_oldest
    }

    #[inline]
    pub fn pop_candidate(
        &mut self,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now_ms: u64,
    ) -> Option<R> {
        let bucket_idx = self.find_index(key)?;
        // QUIRK: retire idle connections at 75% of idle_timeout to avoid racing remote peer keep-alive close.
        let safe_idle_cutoff_ms = (idle_timeout.as_millis() as u64).saturating_mul(3) / 4;
        let max_life_ms = max_lifetime.map(|d| d.as_millis() as u64);

        let bucket = &mut self.buckets.as_mut_slice()[bucket_idx];
        let slots = bucket.page.as_mut()?.slots_mut();

        while bucket.ready_mask != 0 {
            let idx = bucket.ready_mask.trailing_zeros() as usize;
            bucket.ready_mask &= !(1u64 << idx);
            self.total_idle -= 1;
            if bucket.ready_mask == 0 {
                bucket.empty_since_ms = now_ms;
            }
            let Some(mut resource) = slots[idx].take() else {
                continue;
            };
            let is_idle_valid =
                now_ms.saturating_sub(resource.last_used_at_ms()) <= safe_idle_cutoff_ms;
            let is_lifetime_valid = match max_life_ms {
                Some(ttl) => now_ms.saturating_sub(resource.created_at_ms()) <= ttl,
                None => true,
            };
            if is_idle_valid && is_lifetime_valid {
                return Some(resource);
            }
            resource.close();
        }

        if bucket.empty_since_ms == 0 {
            bucket.empty_since_ms = now_ms;
        }
        None
    }

    pub fn pop_random_candidate(
        &mut self,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now_ms: u64,
        seed: u32,
    ) -> Option<R> {
        let bucket_idx = self.find_index(key)?;
        let safe_idle_cutoff_ms = (idle_timeout.as_millis() as u64).saturating_mul(3) / 4;
        let max_life_ms = max_lifetime.map(|d| d.as_millis() as u64);

        let bucket = &mut self.buckets.as_mut_slice()[bucket_idx];
        let slots = bucket.page.as_mut()?.slots_mut();

        while bucket.ready_mask != 0 {
            let count = bucket.ready_mask.count_ones() as u64;
            let pick = if count > 1 {
                ((seed as u64 * count) >> 32) as u32
            } else {
                0
            };
            let mut m = bucket.ready_mask;
            for _ in 0..pick {
                m &= m - 1;
            }
            let idx = m.trailing_zeros() as usize;
            bucket.ready_mask &= !(1u64 << idx);
            self.total_idle -= 1;
            if bucket.ready_mask == 0 {
                bucket.empty_since_ms = now_ms;
            }
            let Some(mut resource) = slots[idx].take() else {
                continue;
            };
            let is_idle_valid =
                now_ms.saturating_sub(resource.last_used_at_ms()) <= safe_idle_cutoff_ms;
            let is_lifetime_valid = match max_life_ms {
                Some(ttl) => now_ms.saturating_sub(resource.created_at_ms()) <= ttl,
                None => true,
            };
            if is_idle_valid && is_lifetime_valid {
                return Some(resource);
            }
            resource.close();
        }

        if bucket.empty_since_ms == 0 {
            bucket.empty_since_ms = now_ms;
        }
        None
    }

    pub fn set_max_idle(&mut self, max_idle: usize) {
        let cap = max_idle.clamp(1, MAX_CONNS_PER_BUCKET) as u8;
        for b in self.buckets.as_mut_slice() {
            b.max_idle = cap;
            let Some(page) = b.page.as_mut() else {
                continue;
            };
            let slots = page.slots_mut();
            while b.ready_mask.count_ones() as u8 > cap {
                let evict_idx = 63 - b.ready_mask.leading_zeros() as usize;
                b.ready_mask &= !(1u64 << evict_idx);
                self.total_idle -= 1;
                if let Some(mut excess) = slots[evict_idx].take() {
                    excess.close();
                }
            }
        }
    }

    fn drain_bucket(&mut self, bucket_idx: usize) -> usize {
        let b = &mut self.buckets.as_mut_slice()[bucket_idx];
        let mut mask = b.ready_mask;
        if mask == 0 {
            return 0;
        }
        b.ready_mask = 0;
        b.empty_since_ms = coarse_millis();
        let drained = mask.count_ones() as usize;
        self.total_idle -= drained;
        if let Some(page) = b.page.as_mut() {
            let slots = page.slots_mut();
            while mask != 0 {
                let idx = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if let Some(mut res) = slots[idx].take() {
                    res.close();
                }
            }
        }
        drained
    }

    pub fn remove_key(&mut self, key: &K) -> usize {
        let Some(idx) = self.find_index(key) else {
            return 0;
        };
        let drained = self.drain_bucket(idx);
        self.keys.swap_remove(idx);
        self.buckets.swap_remove(idx);
        drained
    }

    pub fn drain_matching<F>(&mut self, mut predicate: F) -> usize
    where
        F: FnMut(&K) -> bool,
    {
        let mut total = 0;
        let mut i = 0;
        while i < self.keys.len() {
            if predicate(&self.keys.as_slice()[i]) {
                total += self.drain_bucket(i);
                self.keys.swap_remove(i);
                self.buckets.swap_remove(i);
            } else {
                i += 1;
            }
        }
        total
    }

    pub fn evict_expired(
        &mut self,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> usize {
        let now_ms = coarse_millis();
        let idle_ms = idle_timeout.as_millis() as u64;
        let max_life_ms = max_lifetime.map(|d| d.as_millis() as u64);
        let mut evicted = 0;

        for b in self.buckets.as_mut_slice() {
            if b.ready_mask == 0 {
                continue;
            }
            let Some(page) = b.page.as_mut() else {
                continue;
            };
            let slots = page.slots_mut();
            let mut mask = b.ready_mask;
            while mask != 0 {
                let idx = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let alive = match slots[idx].as_ref() {
                    Some(res) => {
                        let idle_ok = now_ms.saturating_sub(res.last_used_at_ms()) <= idle_ms;
                        let ttl_ok = match max_life_ms {
                            Some(ttl) => now_ms.saturating_sub(res.created_at_ms()) <= ttl,
                            None => true,
                        };
                        res.is_healthy() && idle_ok && ttl_ok
                    }
                    None => false,
                };
                if !alive {
                    b.ready_mask &= !(1u64 << idx);
                    self.total_idle -= 1;
                    if let Some(mut dead) = slots[idx].take() {
                        dead.close();
                    }
                    evicted += 1;
                }
            }
            if b.ready_mask == 0 && b.empty_since_ms == 0 {
                b.empty_since_ms = now_ms;
            }
        }
        evicted
    }

    pub fn prune_empty(&mut self, empty_ttl: Duration) -> usize {
        let now_ms = coarse_millis();
        let ttl_ms = empty_ttl.as_millis() as u64;
        let mut pruned = 0;
        let mut i = 0;
        while i < self.buckets.len() {
            let should_prune = {
                let b = &self.buckets.as_slice()[i];
                b.ready_mask == 0
                    && b.empty_since_ms != 0
                    && now_ms.saturating_sub(b.empty_since_ms) >= ttl_ms
            };
            if should_prune {
                self.keys.swap_remove(i);
                self.buckets.swap_remove(i);
                pruned += 1;
            } else {
                i += 1;
            }
        }
        pruned
    }

    pub fn clear(&mut self) {
        for b_idx in 0..self.buckets.len() {
            self.drain_bucket(b_idx);
        }
        self.keys.clear();
        self.buckets.clear();
        self.total_idle = 0;
    }
}

impl<K: Eq, R: PoolableResource> Default for CoreTable<K, R> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CoreLaneGuard<'a, K, R> {
    lock: &'a AtomicU8,
    table: &'a mut CoreTable<K, R>,
}

impl<K, R> Deref for CoreLaneGuard<'_, K, R> {
    type Target = CoreTable<K, R>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.table
    }
}

impl<K, R> DerefMut for CoreLaneGuard<'_, K, R> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.table
    }
}

impl<K, R> Drop for CoreLaneGuard<'_, K, R> {
    #[inline]
    fn drop(&mut self) {
        self.lock.store(0, Ordering::Release);
    }
}

#[repr(align(64))]
pub struct CoreLane<K, R> {
    lock_state: AtomicU8,
    owner: OwnerId,
    table: UnsafeCell<CoreTable<K, R>>,
    metrics: LaneMetrics,
}

// SAFETY: `CoreLane` owns `CoreTable<K, R>`, which is `Send` when `K: Send, R: Send`.
unsafe impl<K: Send, R: Send> Send for CoreLane<K, R> {}
// SAFETY: All access to `table` is mutually excluded by the `lock_state` Acquire/Release spinlock.
unsafe impl<K: Send, R: Send> Sync for CoreLane<K, R> {}

impl<K: Eq, R: PoolableResource> CoreLane<K, R> {
    pub fn new() -> Self {
        Self::with_owner(register_global_owner("conn_pool:lane"))
    }

    pub fn with_owner(owner: OwnerId) -> Self {
        Self {
            lock_state: AtomicU8::new(0),
            owner,
            table: UnsafeCell::new(CoreTable::with_owner(owner)),
            metrics: LaneMetrics::default(),
        }
    }

    #[inline]
    pub fn owner(&self) -> OwnerId {
        self.owner
    }

    #[inline]
    pub fn lock(&self) -> CoreLaneGuard<'_, K, R> {
        let mut spins = 0u32;
        while self
            .lock_state
            .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            spins = spins.wrapping_add(1);
            if spins & 0x3F == 0 {
                std::thread::yield_now();
            } else {
                std::hint::spin_loop();
            }
        }
        CoreLaneGuard {
            lock: &self.lock_state,
            // SAFETY: `lock_state` CAS `0 -> 1` with Acquire ordering guarantees exclusive access until `CoreLaneGuard::drop`.
            table: unsafe { &mut *self.table.get() },
        }
    }

    #[inline]
    pub fn pop_candidate(
        &self,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now_ms: u64,
    ) -> Option<R> {
        self.lock()
            .pop_candidate(key, idle_timeout, max_lifetime, now_ms)
    }

    #[inline]
    pub fn record_hit(&self) {
        self.metrics.hits.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_miss(&self) {
        self.metrics.misses.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_release(&self) {
        self.metrics.releases.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn record_evictions(&self, count: u64) {
        if count > 0 {
            self.metrics.evictions.fetch_add(count, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn hits(&self) -> u64 {
        self.metrics.hits.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn misses(&self) -> u64 {
        self.metrics.misses.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn releases(&self) -> u64 {
        self.metrics.releases.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn evictions(&self) -> u64 {
        self.metrics.evictions.load(Ordering::Relaxed)
    }

    pub fn reset_stats(&self) {
        self.metrics.hits.store(0, Ordering::Relaxed);
        self.metrics.misses.store(0, Ordering::Relaxed);
        self.metrics.releases.store(0, Ordering::Relaxed);
        self.metrics.evictions.store(0, Ordering::Relaxed);
    }
}

impl<K: Eq, R: PoolableResource> Default for CoreLane<K, R> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CorePool<K, R> {
    lanes: Vec<CoreLane<K, R>>,
    mask: usize,
    owner: OwnerId,
}

impl<K: Eq, R: PoolableResource> CorePool<K, R> {
    pub fn new(lane_count: usize) -> Self {
        Self::with_owner(lane_count, register_global_owner("conn_pool:core"))
    }

    pub fn with_owner(lane_count: usize, owner: OwnerId) -> Self {
        let count = lane_count.max(1).next_power_of_two();
        let mut lanes = Vec::with_capacity(count);
        for _ in 0..count {
            lanes.push(CoreLane::with_owner(owner));
        }
        Self {
            lanes,
            mask: count - 1,
            owner,
        }
    }

    pub fn with_workers(workers: usize) -> Self {
        Self::new(optimal_shard_count(workers))
    }

    #[inline]
    pub fn owner(&self) -> OwnerId {
        self.owner
    }

    #[inline]
    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    #[inline]
    pub fn lane(&self, lane: usize) -> &CoreLane<K, R> {
        &self.lanes[lane & self.mask]
    }

    #[inline]
    pub fn current_lane(&self) -> &CoreLane<K, R> {
        &self.lanes[current_thread_lane() & self.mask]
    }

    #[inline]
    pub fn all_lanes(&self) -> &[CoreLane<K, R>] {
        &self.lanes
    }
}

impl<K: Eq, R: PoolableResource> Default for CorePool<K, R> {
    fn default() -> Self {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(1);
        Self::with_workers(workers)
    }
}
