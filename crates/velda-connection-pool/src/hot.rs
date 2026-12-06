use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::config::optimal_shard_count;
use crate::resource::PoolableResource;
use crate::slab::PageAlignedSlab;
use crate::subpool::SubPool;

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

pub struct HotTable<K, R> {
    keys: PageAlignedSlab<K>,
    pools: PageAlignedSlab<SubPool<R>>,
}

impl<K: Eq, R: PoolableResource> HotTable<K, R> {
    pub fn new() -> Self {
        Self {
            keys: PageAlignedSlab::with_pages(1),
            pools: PageAlignedSlab::with_pages(1),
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
    fn find_index(&self, key: &K) -> Option<usize> {
        self.keys.as_slice().iter().position(|k| k == key)
    }

    #[inline]
    pub fn get_mut(&mut self, key: &K) -> Option<&mut SubPool<R>> {
        let idx = self.find_index(key)?;
        Some(&mut self.pools.as_mut_slice()[idx])
    }

    #[inline]
    pub fn get(&self, key: &K) -> Option<&SubPool<R>> {
        let idx = self.find_index(key)?;
        Some(&self.pools.as_slice()[idx])
    }

    #[inline]
    pub fn get_or_insert_with(&mut self, key: K, max_idle: usize) -> &mut SubPool<R> {
        if let Some(idx) = self.find_index(&key) {
            return &mut self.pools.as_mut_slice()[idx];
        }
        let idx = self.keys.len();
        self.keys.push(key);
        self.pools.push(SubPool::new(max_idle));
        &mut self.pools.as_mut_slice()[idx]
    }

    pub fn insert(&mut self, key: K, pool: SubPool<R>) {
        if let Some(idx) = self.find_index(&key) {
            self.pools.as_mut_slice()[idx] = pool;
            return;
        }
        self.keys.push(key);
        self.pools.push(pool);
    }

    #[inline]
    pub fn remove(&mut self, key: &K) -> Option<SubPool<R>> {
        let idx = self.find_index(key)?;
        self.keys.swap_remove(idx);
        self.pools.swap_remove(idx)
    }

    pub fn retain<F>(&mut self, mut pred: F)
    where
        F: FnMut(&K, &mut SubPool<R>) -> bool,
    {
        let mut i = 0;
        while i < self.keys.len() {
            let keep = {
                let k = &self.keys.as_slice()[i];
                let p = &mut self.pools.as_mut_slice()[i];
                pred(k, p)
            };
            if keep {
                i += 1;
            } else {
                self.keys.swap_remove(i);
                if let Some(mut dropped) = self.pools.swap_remove(i) {
                    dropped.clear();
                }
            }
        }
    }

    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (&K, &SubPool<R>)> {
        self.keys
            .as_slice()
            .iter()
            .zip(self.pools.as_slice().iter())
    }

    #[inline]
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut SubPool<R>)> {
        self.keys
            .as_slice()
            .iter()
            .zip(self.pools.as_mut_slice().iter_mut())
    }

    pub fn clear(&mut self) {
        for pool in self.pools.as_mut_slice() {
            pool.clear();
        }
        self.keys.clear();
        self.pools.clear();
    }
}

impl<K: Eq, R: PoolableResource> Default for HotTable<K, R> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct HotLaneGuard<'a, K, R> {
    lock: &'a AtomicU8,
    table: &'a mut HotTable<K, R>,
}

impl<K, R> Deref for HotLaneGuard<'_, K, R> {
    type Target = HotTable<K, R>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.table
    }
}

impl<K, R> DerefMut for HotLaneGuard<'_, K, R> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.table
    }
}

impl<K, R> Drop for HotLaneGuard<'_, K, R> {
    #[inline]
    fn drop(&mut self) {
        self.lock.store(0, Ordering::Release);
    }
}

#[repr(align(64))]
pub struct HotLane<K, R> {
    lock_state: AtomicU8,
    table: UnsafeCell<HotTable<K, R>>,
    metrics: LaneMetrics,
}

// SAFETY: `HotLane` owns `HotTable<K, R>`, which is `Send` when `K: Send, R: Send`.
unsafe impl<K: Send, R: Send> Send for HotLane<K, R> {}
// SAFETY: All access to `table` is mutually excluded by the `lock_state` Acquire/Release spinlock.
unsafe impl<K: Send, R: Send> Sync for HotLane<K, R> {}

impl<K: Eq, R: PoolableResource> HotLane<K, R> {
    pub fn new() -> Self {
        Self {
            lock_state: AtomicU8::new(0),
            table: UnsafeCell::new(HotTable::new()),
            metrics: LaneMetrics::default(),
        }
    }

    #[inline]
    pub fn lock(&self) -> HotLaneGuard<'_, K, R> {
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
        HotLaneGuard {
            lock: &self.lock_state,
            // SAFETY: `lock_state` CAS `0 -> 1` with Acquire ordering guarantees exclusive access until `HotLaneGuard::drop`.
            table: unsafe { &mut *self.table.get() },
        }
    }

    #[inline]
    pub fn pop_candidate(
        &self,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now: Instant,
    ) -> Option<R> {
        let mut table = self.lock();
        table
            .get_mut(key)
            .and_then(|subpool| subpool.pop_candidate(idle_timeout, max_lifetime, now))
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

impl<K: Eq, R: PoolableResource> Default for HotLane<K, R> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct HotPool<K, R> {
    lanes: Vec<HotLane<K, R>>,
    mask: usize,
}

impl<K: Eq, R: PoolableResource> HotPool<K, R> {
    pub fn new(lane_count: usize) -> Self {
        let count = lane_count.max(1).next_power_of_two();
        let mut lanes = Vec::with_capacity(count);
        for _ in 0..count {
            lanes.push(HotLane::new());
        }
        Self {
            lanes,
            mask: count - 1,
        }
    }

    pub fn with_workers(workers: usize) -> Self {
        Self::new(optimal_shard_count(workers))
    }

    #[inline]
    pub fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    #[inline]
    pub fn lane(&self, lane: usize) -> &HotLane<K, R> {
        &self.lanes[lane & self.mask]
    }

    #[inline]
    pub fn current_lane(&self) -> &HotLane<K, R> {
        self.lane(current_thread_lane())
    }

    #[inline]
    pub fn all_lanes(&self) -> &[HotLane<K, R>] {
        &self.lanes
    }
}

impl<K: Eq, R: PoolableResource> Default for HotPool<K, R> {
    fn default() -> Self {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(1);
        Self::with_workers(workers)
    }
}
