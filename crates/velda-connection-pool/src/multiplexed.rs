use std::cell::UnsafeCell;
use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use velda_core::clock::coarse_millis;
use velda_core::hardware::{prefetch_l1_line, prefetch_l2_range, prefetch_l3_range};
use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, OwnerId, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

use crate::config::{MAX_STREAMS_PER_CONN, probed_shard_count};
use crate::lane::current_thread_lane;
use crate::lease::StreamLease;
use crate::resource::PoolableResource;
use crate::slab::PageAlignedSlab;

pub const MAX_MUX_CONNS_PER_KEY: usize = 64;

#[inline]
fn stream_mask_for_cap(max_streams: u32) -> u64 {
    let cap = max_streams.clamp(1, MAX_STREAMS_PER_CONN);
    if cap >= 64 {
        u64::MAX
    } else {
        (1u64 << cap) - 1
    }
}

#[repr(C, align(64))]
struct MuxBitmap {
    conn_avail_mask: AtomicU64,
    conn_present_mask: AtomicU64,
    conn_goaway_mask: AtomicU64,
    _pad: [u64; 5],
    stream_free_masks: [AtomicU64; MAX_MUX_CONNS_PER_KEY],
}

const _: () = assert!(std::mem::offset_of!(MuxBitmap, stream_free_masks) == 64);
const _: () = assert!(size_of::<MuxBitmap>() == 64 + MAX_MUX_CONNS_PER_KEY * 8);

#[repr(C)]
struct MuxConnSlot<R> {
    resource: UnsafeCell<Option<R>>,
    last_activity_ms: AtomicU64,
    initial_stream_mask: AtomicU64,
}

#[repr(C, align(64))]
struct MuxGroupData<R> {
    bitmap: MuxBitmap,
    slots: [MuxConnSlot<R>; MAX_MUX_CONNS_PER_KEY],
}

pub(crate) struct MuxGroup<R: PoolableResource> {
    region: ArenaRegion,
    _marker: PhantomData<MuxGroupData<R>>,
}

// SAFETY: `MuxGroup<R>` owns its backing `ArenaRegion` and contained `R` values (`R: Send + Sync`).
unsafe impl<R: PoolableResource> Send for MuxGroup<R> {}
// SAFETY: Slot access is synchronized by `MuxBitmap` atomic state transitions (`stream_free_masks[c]` pins live readers).
unsafe impl<R: PoolableResource> Sync for MuxGroup<R> {}

impl<R: PoolableResource> Drop for MuxGroup<R> {
    fn drop(&mut self) {
        let ptr = self.region.as_mut_ptr().cast::<MuxGroupData<R>>();
        // SAFETY: `&mut self` guarantees exclusive access; `ptr` points to initialized `MuxGroupData<R>`.
        let data = unsafe { &mut *ptr };
        for slot in &mut data.slots {
            if let Some(mut res) = slot.resource.get_mut().take() {
                res.close();
            }
        }
        // SAFETY: All `MuxGroupData<R>` fields are valid and owned exclusively until `region` drops.
        unsafe {
            std::ptr::drop_in_place(ptr);
        }
    }
}

impl<R: PoolableResource> MuxGroup<R> {
    fn new(owner: OwnerId) -> Arc<Self> {
        assert!(align_of::<MuxGroupData<R>>() <= PAGE_SIZE);
        let bytes = size_of::<MuxGroupData<R>>();
        let num_pages = bytes.div_ceil(PAGE_SIZE).max(1);
        let mut region = acquire_or_dedicated(owner, num_pages, FLAG_LOCAL);
        // SAFETY: `region` is page-aligned (`PAGE_SIZE >= align_of::<MuxGroupData<R>>()`), large enough, and uniquely owned.
        unsafe {
            let base = region.as_mut_ptr().cast::<MuxGroupData<R>>();
            let bitmap_ptr = std::ptr::addr_of_mut!((*base).bitmap);
            bitmap_ptr.write(MuxBitmap {
                conn_avail_mask: AtomicU64::new(0),
                conn_present_mask: AtomicU64::new(0),
                conn_goaway_mask: AtomicU64::new(0),
                _pad: [0; 5],
                stream_free_masks: [const { AtomicU64::new(0) }; MAX_MUX_CONNS_PER_KEY],
            });
            let slots_ptr = std::ptr::addr_of_mut!((*base).slots).cast::<MuxConnSlot<R>>();
            for i in 0..MAX_MUX_CONNS_PER_KEY {
                slots_ptr.add(i).write(MuxConnSlot {
                    resource: UnsafeCell::new(None),
                    last_activity_ms: AtomicU64::new(0),
                    initial_stream_mask: AtomicU64::new(0),
                });
            }
        }
        Arc::new(Self {
            region,
            _marker: PhantomData,
        })
    }

    #[inline(always)]
    fn data(&self) -> &MuxGroupData<R> {
        // SAFETY: `region` holds initialized `MuxGroupData<R>` for the entire lifetime of `MuxGroup<R>`.
        unsafe { &*self.region.as_ptr().cast::<MuxGroupData<R>>() }
    }

    #[inline(always)]
    pub(crate) fn slot_resource(&self, conn_idx: usize) -> &R {
        debug_assert!(conn_idx < MAX_MUX_CONNS_PER_KEY);
        // SAFETY: Caller holds a live `StreamLease` pinning `stream_free_masks[conn_idx]` (bit cleared),
        // preventing concurrent eviction or mutation of `slots[conn_idx].resource`.
        unsafe {
            (*self.data().slots[conn_idx].resource.get())
                .as_ref()
                .expect("StreamLease references empty MuxGroup slot")
        }
    }

    #[inline]
    pub(crate) fn active_streams(&self, conn_idx: usize) -> u32 {
        let data = self.data();
        let init = data.slots[conn_idx]
            .initial_stream_mask
            .load(Ordering::Acquire);
        let free = data.bitmap.stream_free_masks[conn_idx].load(Ordering::Acquire);
        (init & !free).count_ones()
    }

    #[inline]
    pub(crate) fn mark_goaway(&self, conn_idx: usize) {
        let bit = 1u64 << conn_idx;
        let bm = &self.data().bitmap;
        bm.conn_goaway_mask.fetch_or(bit, Ordering::Release);
        bm.conn_avail_mask.fetch_and(!bit, Ordering::AcqRel);
    }

    #[inline]
    pub(crate) fn release_stream(&self, conn_idx: usize, stream_idx: usize) {
        let data = self.data();
        let stream_bit = 1u64 << stream_idx;
        let prev = data.bitmap.stream_free_masks[conn_idx].fetch_or(stream_bit, Ordering::AcqRel);
        let init = data.slots[conn_idx]
            .initial_stream_mask
            .load(Ordering::Relaxed);
        if (prev | stream_bit) == init {
            data.slots[conn_idx]
                .last_activity_ms
                .store(coarse_millis(), Ordering::Release);
            prefetch_l3_range(
                &data.slots[conn_idx] as *const MuxConnSlot<R> as *const u8,
                size_of::<MuxConnSlot<R>>(),
            );
        }
        if prev == 0 {
            let conn_bit = 1u64 << conn_idx;
            let goaway = data.bitmap.conn_goaway_mask.load(Ordering::Acquire);
            let present = data.bitmap.conn_present_mask.load(Ordering::Acquire);
            if (goaway & conn_bit) == 0 && (present & conn_bit) != 0 {
                data.bitmap
                    .conn_avail_mask
                    .fetch_or(conn_bit, Ordering::AcqRel);
                if (data.bitmap.conn_goaway_mask.load(Ordering::Acquire) & conn_bit) != 0 {
                    data.bitmap
                        .conn_avail_mask
                        .fetch_and(!conn_bit, Ordering::AcqRel);
                }
            }
        }
    }

    #[inline]
    fn is_slot_idle_at_risk(&self, conn_idx: usize, safe_cutoff_ms: u64, now_ms: u64) -> bool {
        let last_ms = self.data().slots[conn_idx]
            .last_activity_ms
            .load(Ordering::Acquire);
        now_ms.saturating_sub(last_ms) >= safe_cutoff_ms
    }

    #[inline]
    fn is_slot_idle_expired(&self, conn_idx: usize, idle_timeout_ms: u64, now_ms: u64) -> bool {
        let last_ms = self.data().slots[conn_idx]
            .last_activity_ms
            .load(Ordering::Acquire);
        now_ms.saturating_sub(last_ms) >= idle_timeout_ms
    }

    fn try_acquire_stream(
        self: &Arc<Self>,
        safe_cutoff_ms: u64,
        now_ms: u64,
        idle_only: bool,
    ) -> Option<StreamLease<R>> {
        let data = self.data();
        let bm = &data.bitmap;
        prefetch_l1_line(bm as *const MuxBitmap as *const u8);
        let mut avail = bm.conn_avail_mask.load(Ordering::Acquire);

        while avail != 0 {
            let c = avail.trailing_zeros() as usize;
            avail &= avail - 1;
            let c_bit = 1u64 << c;

            if (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) != 0 {
                bm.conn_avail_mask.fetch_and(!c_bit, Ordering::AcqRel);
                continue;
            }

            prefetch_l1_line(&bm.stream_free_masks[c] as *const AtomicU64 as *const u8);
            prefetch_l2_range(
                &data.slots[c] as *const MuxConnSlot<R> as *const u8,
                size_of::<MuxConnSlot<R>>(),
            );
            let init = data.slots[c].initial_stream_mask.load(Ordering::Acquire);
            let mut free = bm.stream_free_masks[c].load(Ordering::Acquire);
            loop {
                if free == 0 {
                    bm.conn_avail_mask.fetch_and(!c_bit, Ordering::AcqRel);
                    break;
                }
                if idle_only && free != init {
                    break;
                }
                let s = free.trailing_zeros() as usize;
                let next = free & !(1u64 << s);
                match bm.stream_free_masks[c].compare_exchange_weak(
                    free,
                    next,
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        let was_idle = free == init;
                        let goaway = (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) != 0;
                        let healthy = self.slot_resource(c).is_healthy();
                        let at_risk =
                            was_idle && self.is_slot_idle_at_risk(c, safe_cutoff_ms, now_ms);
                        if goaway || !healthy || at_risk {
                            if !healthy {
                                self.mark_goaway(c);
                            }
                            self.release_stream(c, s);
                            break;
                        }
                        if next == 0 {
                            bm.conn_avail_mask.fetch_and(!c_bit, Ordering::AcqRel);
                        }
                        return Some(StreamLease {
                            group: Arc::clone(self),
                            conn_idx: c as u8,
                            stream_idx: s as u8,
                        });
                    }
                    Err(actual) => free = actual,
                }
            }
        }
        None
    }

    fn insert_slot_under_lock(
        self: &Arc<Self>,
        resource: R,
        max_streams: u32,
        take_lease: bool,
    ) -> Result<Option<StreamLease<R>>, R> {
        let data = self.data();
        let bm = &data.bitmap;
        let present = bm.conn_present_mask.load(Ordering::Acquire);
        let free_conns = !present;
        if free_conns == 0 {
            return Err(resource);
        }
        let c = free_conns.trailing_zeros() as usize;
        let c_bit = 1u64 << c;
        let init_mask = stream_mask_for_cap(max_streams);
        let initial_free = if take_lease {
            init_mask & !1u64
        } else {
            init_mask
        };

        // SAFETY: Caller holds `MuxShard` lock and bit `c` is cleared in `conn_present_mask` and `stream_free_masks[c] == 0`,
        // so no concurrent reader or writer can access `slots[c].resource`.
        unsafe {
            *data.slots[c].resource.get() = Some(resource);
        }
        data.slots[c]
            .last_activity_ms
            .store(coarse_millis(), Ordering::Release);
        data.slots[c]
            .initial_stream_mask
            .store(init_mask, Ordering::Release);
        if take_lease {
            prefetch_l2_range(
                &data.slots[c] as *const MuxConnSlot<R> as *const u8,
                size_of::<MuxConnSlot<R>>(),
            );
        } else {
            prefetch_l3_range(
                &data.slots[c] as *const MuxConnSlot<R> as *const u8,
                size_of::<MuxConnSlot<R>>(),
            );
        }
        bm.conn_goaway_mask.fetch_and(!c_bit, Ordering::Release);
        bm.stream_free_masks[c].store(initial_free, Ordering::Release);
        bm.conn_present_mask.fetch_or(c_bit, Ordering::Release);
        if initial_free != 0 {
            bm.conn_avail_mask.fetch_or(c_bit, Ordering::Release);
        }

        if take_lease {
            Ok(Some(StreamLease {
                group: Arc::clone(self),
                conn_idx: c as u8,
                stream_idx: 0,
            }))
        } else {
            Ok(None)
        }
    }

    fn evict_idle_under_lock(&self, idle_timeout_ms: u64, now_ms: u64) -> usize {
        let data = self.data();
        let bm = &data.bitmap;
        let mut present = bm.conn_present_mask.load(Ordering::Acquire);
        let mut evicted = 0;

        while present != 0 {
            let c = present.trailing_zeros() as usize;
            present &= present - 1;
            let c_bit = 1u64 << c;
            let init = data.slots[c].initial_stream_mask.load(Ordering::Acquire);
            let free = bm.stream_free_masks[c].load(Ordering::Acquire);
            if free != init || init == 0 {
                continue;
            }

            let goaway = (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) != 0;
            // SAFETY: Caller holds `MuxShard` lock, preventing concurrent eviction/registration on slot `c`,
            // and bit `c` is present in `conn_present_mask` so `slots[c].resource` is `Some`.
            let healthy = unsafe {
                (*data.slots[c].resource.get())
                    .as_ref()
                    .is_some_and(PoolableResource::is_healthy)
            };
            let expired = self.is_slot_idle_expired(c, idle_timeout_ms, now_ms);
            if !goaway && healthy && !expired {
                continue;
            }

            bm.conn_avail_mask.fetch_and(!c_bit, Ordering::AcqRel);
            if bm.stream_free_masks[c]
                .compare_exchange(init, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                // SAFETY: `CAS(init -> 0)` proved zero active `StreamLease`s and locked out all concurrent acquires;
                // `MuxShard` lock serializes all writers.
                let old = unsafe { (*data.slots[c].resource.get()).take() };
                if let Some(mut res) = old {
                    res.close();
                }
                data.slots[c]
                    .initial_stream_mask
                    .store(0, Ordering::Release);
                bm.conn_goaway_mask.fetch_and(!c_bit, Ordering::Release);
                bm.conn_present_mask.fetch_and(!c_bit, Ordering::Release);
                evicted += 1;
            } else if !goaway
                && bm.stream_free_masks[c].load(Ordering::Acquire) != 0
                && (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) == 0
            {
                bm.conn_avail_mask.fetch_or(c_bit, Ordering::Release);
            }
        }
        evicted
    }

    fn reclaim_one_slot_under_lock(&self) -> bool {
        let data = self.data();
        let bm = &data.bitmap;
        let mut present = bm.conn_present_mask.load(Ordering::Acquire);
        let mut oldest_idle: Option<(usize, u64)> = None;

        while present != 0 {
            let c = present.trailing_zeros() as usize;
            present &= present - 1;
            let c_bit = 1u64 << c;
            let init = data.slots[c].initial_stream_mask.load(Ordering::Acquire);
            if init == 0 || bm.stream_free_masks[c].load(Ordering::Acquire) != init {
                continue;
            }
            let goaway = (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) != 0;
            // SAFETY: Caller holds `MuxShard` lock and bit `c` is present in `conn_present_mask`.
            let healthy = unsafe {
                (*data.slots[c].resource.get())
                    .as_ref()
                    .is_some_and(PoolableResource::is_healthy)
            };
            if goaway || !healthy {
                if self.try_reclaim_slot_under_lock(c, init) {
                    return true;
                }
                continue;
            }
            let ts = data.slots[c].last_activity_ms.load(Ordering::Acquire);
            if oldest_idle.is_none_or(|(_, best_ts)| ts < best_ts) {
                oldest_idle = Some((c, ts));
            }
        }

        if let Some((c, _)) = oldest_idle {
            let init = data.slots[c].initial_stream_mask.load(Ordering::Acquire);
            if init != 0 {
                return self.try_reclaim_slot_under_lock(c, init);
            }
        }
        false
    }

    fn try_reclaim_slot_under_lock(&self, c: usize, init: u64) -> bool {
        let data = self.data();
        let bm = &data.bitmap;
        let c_bit = 1u64 << c;
        bm.conn_avail_mask.fetch_and(!c_bit, Ordering::AcqRel);
        if bm.stream_free_masks[c]
            .compare_exchange(init, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            // SAFETY: `CAS(init -> 0)` proved zero active `StreamLease`s and locked out all concurrent acquires;
            // `MuxShard` lock serializes all writers.
            let old = unsafe { (*data.slots[c].resource.get()).take() };
            if let Some(mut res) = old {
                res.close();
            }
            data.slots[c]
                .initial_stream_mask
                .store(0, Ordering::Release);
            bm.conn_goaway_mask.fetch_and(!c_bit, Ordering::Release);
            bm.conn_present_mask.fetch_and(!c_bit, Ordering::Release);
            return true;
        }
        if (bm.conn_goaway_mask.load(Ordering::Acquire) & c_bit) == 0
            && bm.stream_free_masks[c].load(Ordering::Acquire) != 0
        {
            bm.conn_avail_mask.fetch_or(c_bit, Ordering::Release);
        }
        false
    }

    fn drain_all_under_lock(&self) -> usize {
        let data = self.data();
        let bm = &data.bitmap;
        let mut present = bm.conn_present_mask.load(Ordering::Acquire);
        let mut drained = 0;

        while present != 0 {
            let c = present.trailing_zeros() as usize;
            present &= present - 1;
            let c_bit = 1u64 << c;
            self.mark_goaway(c);
            drained += 1;

            let init = data.slots[c].initial_stream_mask.load(Ordering::Acquire);
            if init != 0
                && bm.stream_free_masks[c]
                    .compare_exchange(init, 0, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                // SAFETY: `CAS(init -> 0)` proved zero active `StreamLease`s and locked out future acquires.
                let old = unsafe { (*data.slots[c].resource.get()).take() };
                if let Some(mut res) = old {
                    res.close();
                }
                data.slots[c]
                    .initial_stream_mask
                    .store(0, Ordering::Release);
                bm.conn_goaway_mask.fetch_and(!c_bit, Ordering::Release);
                bm.conn_present_mask.fetch_and(!c_bit, Ordering::Release);
            }
        }
        drained
    }

    #[inline]
    fn connection_count(&self) -> usize {
        self.data()
            .bitmap
            .conn_present_mask
            .load(Ordering::Acquire)
            .count_ones() as usize
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.data().bitmap.conn_present_mask.load(Ordering::Acquire) == 0
    }

    fn total_active_streams(&self) -> u32 {
        let data = self.data();
        let mut present = data.bitmap.conn_present_mask.load(Ordering::Acquire);
        let mut total = 0;
        while present != 0 {
            let c = present.trailing_zeros() as usize;
            present &= present - 1;
            total += self.active_streams(c);
        }
        total
    }

    fn has_headroom_under_lock(&self, max_streams: u32) -> bool {
        let data = self.data();
        let bm = &data.bitmap;
        let effective_cap = max_streams.clamp(1, MAX_STREAMS_PER_CONN);
        let high_load_threshold = effective_cap.saturating_mul(3) / 4;
        let mut avail = bm.conn_avail_mask.load(Ordering::Acquire);
        let goaway = bm.conn_goaway_mask.load(Ordering::Acquire);
        avail &= !goaway;

        while avail != 0 {
            let c = avail.trailing_zeros() as usize;
            avail &= avail - 1;
            // SAFETY: Caller holds `MuxShard` lock and `c` is present in `conn_avail_mask`.
            let healthy = unsafe {
                (*data.slots[c].resource.get())
                    .as_ref()
                    .is_some_and(PoolableResource::is_healthy)
            };
            if healthy && self.active_streams(c) < high_load_threshold {
                return true;
            }
        }
        false
    }
}

struct MuxTable<K, R: PoolableResource> {
    owner: OwnerId,
    keys: PageAlignedSlab<K>,
    groups: PageAlignedSlab<Arc<MuxGroup<R>>>,
}

impl<K: Eq, R: PoolableResource> MuxTable<K, R> {
    fn with_owner(owner: OwnerId) -> Self {
        Self {
            owner,
            keys: PageAlignedSlab::with_pages_and_owner(1, owner),
            groups: PageAlignedSlab::with_pages_and_owner(1, owner),
        }
    }

    #[inline]
    fn get(&self, key: &K) -> Option<&Arc<MuxGroup<R>>> {
        let idx = self.keys.as_slice().iter().position(|k| k == key)?;
        Some(&self.groups.as_slice()[idx])
    }

    #[inline]
    fn get_or_insert(&mut self, key: K) -> &Arc<MuxGroup<R>> {
        if let Some(idx) = self.keys.as_slice().iter().position(|k| k == &key) {
            return &self.groups.as_slice()[idx];
        }
        let idx = self.keys.len();
        self.keys.push(key);
        self.groups.push(MuxGroup::new(self.owner));
        &self.groups.as_slice()[idx]
    }

    fn retain_non_empty(&mut self) {
        let mut i = 0;
        while i < self.keys.len() {
            if self.groups.as_slice()[i].is_empty() {
                self.keys.swap_remove(i);
                self.groups.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }
}

struct MuxShardGuard<'a, K, R: PoolableResource> {
    lock: &'a AtomicU8,
    table: &'a mut MuxTable<K, R>,
}

impl<K, R: PoolableResource> Deref for MuxShardGuard<'_, K, R> {
    type Target = MuxTable<K, R>;
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.table
    }
}

impl<K, R: PoolableResource> DerefMut for MuxShardGuard<'_, K, R> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.table
    }
}

impl<K, R: PoolableResource> Drop for MuxShardGuard<'_, K, R> {
    #[inline]
    fn drop(&mut self) {
        self.lock.store(0, Ordering::Release);
    }
}

#[repr(align(64))]
struct MuxShard<K, R: PoolableResource> {
    lock_state: AtomicU8,
    owner: OwnerId,
    table: UnsafeCell<MuxTable<K, R>>,
}

// SAFETY: `MuxShard` owns `MuxTable<K, R>`, which is `Send` when `K: Send, R: Send`.
unsafe impl<K: Send, R: PoolableResource + Send> Send for MuxShard<K, R> {}
// SAFETY: All access to `table` is mutually excluded by the `lock_state` Acquire/Release spinlock.
unsafe impl<K: Send, R: PoolableResource + Send> Sync for MuxShard<K, R> {}

impl<K: Eq, R: PoolableResource> MuxShard<K, R> {
    fn with_owner(owner: OwnerId) -> Self {
        Self {
            lock_state: AtomicU8::new(0),
            owner,
            table: UnsafeCell::new(MuxTable::with_owner(owner)),
        }
    }

    #[inline]
    fn lock(&self) -> MuxShardGuard<'_, K, R> {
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
        MuxShardGuard {
            lock: &self.lock_state,
            // SAFETY: `lock_state` CAS `0 -> 1` with Acquire ordering guarantees exclusive access until `MuxShardGuard::drop`.
            table: unsafe { &mut *self.table.get() },
        }
    }
}

pub struct MultiplexedPool<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    shards: Box<[MuxShard<K, R>]>,
    mask: usize,
}

impl<K, R> Default for MultiplexedPool<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    fn default() -> Self {
        Self::with_shards(probed_shard_count())
    }
}

impl<K, R> MultiplexedPool<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_shards(shard_count: usize) -> Self {
        Self::with_shards_and_owner(shard_count, register_global_owner("conn_pool:mux"))
    }

    pub fn with_shards_and_owner(shard_count: usize, owner: OwnerId) -> Self {
        let count = shard_count.max(1).next_power_of_two();
        let mut shards = Vec::with_capacity(count);
        for _ in 0..count {
            shards.push(MuxShard::with_owner(owner));
        }

        Self {
            shards: shards.into_boxed_slice(),
            mask: count - 1,
        }
    }

    pub fn with_max_connections_per_key(self, _max: usize) -> Self {
        self
    }

    pub fn with_options(shard_count: usize, _max_connections_per_key: usize) -> Self {
        Self::with_shards(shard_count)
    }

    #[inline]
    fn shard_for_lane(&self, lane: usize) -> &MuxShard<K, R> {
        &self.shards[lane & self.mask]
    }

    fn acquire_stream_from_shard(
        &self,
        shard: &MuxShard<K, R>,
        key: &K,
        safe_cutoff_ms: u64,
        now_ms: u64,
        idle_only: bool,
    ) -> Option<StreamLease<R>> {
        let group = {
            let guard = shard.lock();
            Arc::clone(guard.get(key)?)
        };
        group.try_acquire_stream(safe_cutoff_ms, now_ms, idle_only)
    }

    pub fn connection_count(&self, key: &K) -> usize {
        let mut total = 0;
        for shard in self.shards.iter() {
            let guard = shard.lock();
            if let Some(group) = guard.get(key) {
                total += group.connection_count();
            }
        }
        total
    }

    #[inline]
    pub fn connection_count_for_lane(&self, key: &K, lane: usize) -> usize {
        let shard = self.shard_for_lane(lane);
        let guard = shard.lock();
        guard.get(key).map_or(0, |g| g.connection_count())
    }

    #[inline]
    pub fn has_headroom_for_lane(&self, key: &K, lane: usize, max_streams: u32) -> bool {
        let shard = self.shard_for_lane(lane);
        let guard = shard.lock();
        let Some(group) = guard.get(key) else {
            return false;
        };
        group.has_headroom_under_lock(max_streams)
    }

    #[inline]
    pub fn acquire_stream(&self, key: &K, idle_timeout: Duration) -> Option<StreamLease<R>> {
        let safe_cutoff_ms = crate::config::safe_idle_cutoff_ms(idle_timeout);
        self.acquire_stream_ms(key, safe_cutoff_ms)
    }

    pub fn acquire_stream_ms(&self, key: &K, safe_cutoff_ms: u64) -> Option<StreamLease<R>> {
        let now_ms = coarse_millis();
        let lane = current_thread_lane();
        let local_shard = self.shard_for_lane(lane);

        if let Some(lease) =
            self.acquire_stream_from_shard(local_shard, key, safe_cutoff_ms, now_ms, false)
        {
            return Some(lease);
        }

        for shard in self.shards.iter() {
            if !std::ptr::eq(shard, local_shard)
                && let Some(lease) =
                    self.acquire_stream_from_shard(shard, key, safe_cutoff_ms, now_ms, false)
            {
                return Some(lease);
            }
        }

        None
    }

    #[inline]
    pub fn acquire_idle_stream(&self, key: &K, idle_timeout: Duration) -> Option<StreamLease<R>> {
        let safe_cutoff_ms = crate::config::safe_idle_cutoff_ms(idle_timeout);
        self.acquire_idle_stream_ms(key, safe_cutoff_ms)
    }

    pub fn acquire_idle_stream_ms(&self, key: &K, safe_cutoff_ms: u64) -> Option<StreamLease<R>> {
        let now_ms = coarse_millis();
        let lane = current_thread_lane();
        let local_shard = self.shard_for_lane(lane);
        self.acquire_stream_from_shard(local_shard, key, safe_cutoff_ms, now_ms, true)
    }

    pub fn register(&self, key: K, resource: R, max_streams: u32) -> StreamLease<R> {
        let lane = current_thread_lane();
        let shard = self.shard_for_lane(lane);
        let mut guard = shard.lock();
        let group = Arc::clone(guard.get_or_insert(key));
        match group.insert_slot_under_lock(resource, max_streams, true) {
            Ok(Some(lease)) => lease,
            Ok(None) => unreachable!(),
            Err(res) => {
                let _ = group.reclaim_one_slot_under_lock();
                match group.insert_slot_under_lock(res, max_streams, true) {
                    Ok(Some(lease)) => lease,
                    Ok(None) => unreachable!(),
                    Err(overflow) => {
                        let overflow_group = MuxGroup::new(shard.owner);
                        overflow_group
                            .insert_slot_under_lock(overflow, max_streams, true)
                            .ok()
                            .flatten()
                            .expect("Fresh MuxGroup must accept slot 0")
                    }
                }
            }
        }
    }

    pub fn register_warmed_to_lane(&self, key: K, lane: usize, resource: R, max_streams: u32) {
        if !resource.is_healthy() {
            let mut dead = resource;
            dead.close();
            return;
        }
        let shard = self.shard_for_lane(lane);
        let mut guard = shard.lock();
        let group = Arc::clone(guard.get_or_insert(key));
        if let Err(res) = group.insert_slot_under_lock(resource, max_streams, false) {
            let _ = group.reclaim_one_slot_under_lock();
            if let Err(mut rejected) = group.insert_slot_under_lock(res, max_streams, false) {
                rejected.close();
            }
        }
    }

    pub fn total_connections(&self) -> usize {
        let mut total = 0;
        for shard in self.shards.iter() {
            let guard = shard.lock();
            total += guard
                .groups
                .as_slice()
                .iter()
                .map(|g| g.connection_count())
                .sum::<usize>();
        }
        total
    }

    pub fn total_active_streams(&self) -> u32 {
        let mut total = 0;
        for shard in self.shards.iter() {
            let guard = shard.lock();
            total += guard
                .groups
                .as_slice()
                .iter()
                .map(|g| g.total_active_streams())
                .sum::<u32>();
        }
        total
    }

    pub fn evict_idle_lane(&self, lane: usize, idle_timeout: Duration) -> usize {
        let now_ms = coarse_millis();
        let idle_timeout_ms = crate::config::duration_to_ms_sat(idle_timeout);
        let shard = self.shard_for_lane(lane);
        let mut guard = shard.lock();
        let mut evicted = 0;
        for group in guard.groups.as_slice() {
            evicted += group.evict_idle_under_lock(idle_timeout_ms, now_ms);
        }
        guard.retain_non_empty();
        evicted
    }

    pub fn evict_idle(&self, idle_timeout: Duration) -> usize {
        let now_ms = coarse_millis();
        let idle_timeout_ms = crate::config::duration_to_ms_sat(idle_timeout);
        let mut evicted = 0;
        for shard in self.shards.iter() {
            let mut guard = shard.lock();
            for group in guard.groups.as_slice() {
                evicted += group.evict_idle_under_lock(idle_timeout_ms, now_ms);
            }
            guard.retain_non_empty();
        }
        evicted
    }

    pub fn drain_matching<F>(&self, predicate: F) -> usize
    where
        F: Fn(&K) -> bool,
    {
        let mut drained = 0;
        for shard in self.shards.iter() {
            let mut guard = shard.lock();
            let mut i = 0;
            while i < guard.keys.len() {
                if predicate(&guard.keys.as_slice()[i]) {
                    let group = Arc::clone(&guard.groups.as_slice()[i]);
                    drained += group.drain_all_under_lock();
                    guard.keys.swap_remove(i);
                    guard.groups.swap_remove(i);
                } else {
                    i += 1;
                }
            }
        }
        drained
    }
}
