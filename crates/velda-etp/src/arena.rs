use std::cell::UnsafeCell;
use std::fmt;
use std::marker::PhantomData;
use std::mem::{MaybeUninit, align_of, size_of};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tokio::sync::Semaphore;
use velda_core::hardware::{prefetch_l1_line, prefetch_l2_range, prefetch_l3_range};
use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, PAGE_SIZE as ARENA_PAGE_SIZE, acquire_or_dedicated,
    register_global_owner,
};
use velda_core::worker::current_l3_lane;

pub(crate) const PAGE_SIZE: usize = ARENA_PAGE_SIZE;
pub const SLOTS_PER_CORE: usize = 64;

static CONFIGURED_LANE_COUNT: AtomicUsize = AtomicUsize::new(1);

#[inline]
pub fn set_worker_lane_count(lanes: usize) {
    CONFIGURED_LANE_COUNT.store(lanes.max(1), Ordering::Release);
}

#[inline]
pub fn worker_lane_count() -> usize {
    CONFIGURED_LANE_COUNT.load(Ordering::Acquire).max(1)
}

#[inline]
pub(crate) const fn fastmod_u32_recip(len: usize) -> u64 {
    if len <= 1 {
        0
    } else {
        (u64::MAX / (len as u64)).wrapping_add(1)
    }
}

#[inline(always)]
pub(crate) const fn fastmod_u32(n: u32, recip: u64, len: usize) -> usize {
    let lowbits = recip.wrapping_mul(n as u64);
    (((lowbits as u128) * (len as u128)) >> 64) as usize
}

#[repr(C, align(64))]
pub(crate) struct ArenaControlLine {
    pub(crate) ready_bitmap: AtomicU64,
    pub(crate) busy_bitmap: AtomicU64,
    pub(crate) init_bitmap: AtomicU64,
    _pad: [u8; 40],
}

const _: () = assert!(size_of::<ArenaControlLine>() == 64);
const _: () = assert!(align_of::<ArenaControlLine>() == 64);

#[repr(C, align(64))]
pub(crate) struct ArenaSlot<C> {
    conn: UnsafeCell<MaybeUninit<C>>,
    last_used_sec: AtomicU64,
}

const _: () = assert!(size_of::<ArenaSlot<crate::connect::EtpStream>>() == 64);
const _: () = assert!(size_of::<ArenaSlot<tokio::net::UdpSocket>>() == 64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadyAcquire {
    Hit(u8),
    Empty,
}

#[repr(align(64))]
pub(crate) struct LaneArena<C> {
    ctrl: ArenaControlLine,
    region: ArenaRegion,
    pub(crate) semaphore: Semaphore,
    _marker: PhantomData<ArenaSlot<C>>,
}

// SAFETY: Slots are transferred exclusively via Acquire/Release atomic bitmaps and C: Send.
unsafe impl<C: Send> Send for LaneArena<C> {}
// SAFETY: Concurrent access to slots is serialized by atomic ready/busy/init bitmap ownership.
unsafe impl<C: Send> Sync for LaneArena<C> {}

impl<C> LaneArena<C> {
    fn new() -> Self {
        let slot_size = size_of::<ArenaSlot<C>>();
        let required_bytes = SLOTS_PER_CORE * slot_size;
        let total_pages = required_bytes.div_ceil(PAGE_SIZE).max(1);
        let byte_len = total_pages * PAGE_SIZE;

        let owner = register_global_owner("etp_arena");
        let mut region = acquire_or_dedicated(owner, total_pages, FLAG_LOCAL);
        region.as_mut_slice()[..byte_len].fill(0);

        Self {
            ctrl: ArenaControlLine {
                ready_bitmap: AtomicU64::new(0),
                busy_bitmap: AtomicU64::new(0),
                init_bitmap: AtomicU64::new(0),
                _pad: [0u8; 40],
            },
            region,
            semaphore: Semaphore::new(SLOTS_PER_CORE),
            _marker: PhantomData,
        }
    }

    #[inline(always)]
    unsafe fn slot_ptr(&self, idx: u8) -> *mut ArenaSlot<C> {
        let idx = idx as usize;
        debug_assert!(idx < SLOTS_PER_CORE);
        // SAFETY: Caller guarantees idx < SLOTS_PER_CORE and region spans SLOTS_PER_CORE * size_of::<ArenaSlot<C>>().
        unsafe {
            let base = self.region.as_ptr().cast_mut();
            if size_of::<ArenaSlot<C>>() == 64 {
                base.add(idx << 6) as *mut ArenaSlot<C>
            } else {
                (base as *mut ArenaSlot<C>).add(idx)
            }
        }
    }

    #[inline]
    pub(crate) fn ready_count(&self) -> usize {
        self.ctrl.ready_bitmap.load(Ordering::Relaxed).count_ones() as usize
    }

    #[inline]
    pub(crate) fn active_count(&self) -> usize {
        let active = self.ctrl.ready_bitmap.load(Ordering::Acquire)
            | self.ctrl.busy_bitmap.load(Ordering::Acquire)
            | self.ctrl.init_bitmap.load(Ordering::Acquire);
        active.count_ones() as usize
    }

    pub(crate) fn try_acquire_ready_slot(&self, idle_timeout_secs: u64) -> ReadyAcquire {
        prefetch_l1_line(&self.ctrl as *const ArenaControlLine as *const u8);

        loop {
            let mut bits = self.ctrl.ready_bitmap.load(Ordering::Acquire);
            if bits == 0 {
                return ReadyAcquire::Empty;
            }
            while bits != 0 {
                let tz = bits.trailing_zeros() as u8;
                let bit = 1u64 << tz;
                bits &= !bit;

                let prev = self.ctrl.ready_bitmap.fetch_and(!bit, Ordering::Acquire);
                if (prev & bit) == 0 {
                    continue;
                }

                self.ctrl.busy_bitmap.fetch_or(bit, Ordering::Relaxed);
                // SAFETY: tz < 64 == SLOTS_PER_CORE.
                let slot = unsafe { &*self.slot_ptr(tz) };
                prefetch_l2_range(
                    slot as *const ArenaSlot<C> as *const u8,
                    size_of::<ArenaSlot<C>>(),
                );

                let last_used = slot.last_used_sec.load(Ordering::Relaxed);
                let now = velda_core::clock::coarse_sec();
                if now.saturating_sub(last_used) > idle_timeout_secs {
                    // SAFETY: Slot was ready (hence initialized) and exclusively owned by us.
                    unsafe {
                        (*slot.conn.get()).assume_init_drop();
                    }
                    self.ctrl.init_bitmap.fetch_and(!bit, Ordering::Release);
                    self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
                    continue;
                }

                return ReadyAcquire::Hit(tz);
            }
        }
    }

    pub(crate) fn reclaim_idle_slots(&self, idle_timeout_secs: u64) -> usize {
        let now = velda_core::clock::coarse_sec();
        let mut bits = self.ctrl.ready_bitmap.load(Ordering::Acquire);
        let mut reclaimed = 0usize;

        while bits != 0 {
            let tz = bits.trailing_zeros() as u8;
            let bit = 1u64 << tz;
            bits &= !bit;

            // SAFETY: tz < 64 == SLOTS_PER_CORE; last_used_sec is AtomicU64.
            let slot = unsafe { &*self.slot_ptr(tz) };
            let approx_last = slot.last_used_sec.load(Ordering::Relaxed);
            if now.saturating_sub(approx_last) <= idle_timeout_secs {
                continue;
            }

            let prev = self.ctrl.ready_bitmap.fetch_and(!bit, Ordering::Acquire);
            if (prev & bit) == 0 {
                continue;
            }

            self.ctrl.busy_bitmap.fetch_or(bit, Ordering::Relaxed);
            let exact_last = slot.last_used_sec.load(Ordering::Relaxed);
            if now.saturating_sub(exact_last) > idle_timeout_secs {
                // SAFETY: Slot was ready (hence initialized) and exclusively owned by us.
                unsafe {
                    (*slot.conn.get()).assume_init_drop();
                }
                self.ctrl.init_bitmap.fetch_and(!bit, Ordering::Release);
                self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
                reclaimed += 1;
            } else {
                self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
                self.ctrl.ready_bitmap.fetch_or(bit, Ordering::Release);
            }
        }

        reclaimed
    }

    pub(crate) fn claim_empty_slot(&self) -> Option<ClaimedSlotGuard<'_, C>> {
        prefetch_l1_line(&self.ctrl as *const ArenaControlLine as *const u8);

        loop {
            let occupied = self.ctrl.init_bitmap.load(Ordering::Acquire)
                | self.ctrl.busy_bitmap.load(Ordering::Acquire)
                | self.ctrl.ready_bitmap.load(Ordering::Acquire);
            let mut free = !occupied;
            if free == 0 {
                return None;
            }
            while free != 0 {
                let tz = free.trailing_zeros() as u8;
                let bit = 1u64 << tz;
                free &= !bit;

                let prev_busy = self.ctrl.busy_bitmap.fetch_or(bit, Ordering::Acquire);
                if (prev_busy & bit) != 0 {
                    continue;
                }

                let still_occupied = (self.ctrl.init_bitmap.load(Ordering::Acquire)
                    | self.ctrl.ready_bitmap.load(Ordering::Acquire))
                    & bit;
                if still_occupied != 0 {
                    self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
                    continue;
                }

                return Some(ClaimedSlotGuard {
                    lane: self,
                    slot_idx: tz,
                });
            }
        }
    }

    pub(crate) fn write_leased_slot(&self, idx: u8, conn: C) {
        let bit = 1u64 << idx;
        // SAFETY: idx was claimed via claim_empty_slot, so idx < SLOTS_PER_CORE and slot is exclusively ours.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Exclusive busy ownership of uninitialized slot.
        unsafe {
            (*slot.conn.get()).write(conn);
        }
        slot.last_used_sec
            .store(velda_core::clock::coarse_sec(), Ordering::Relaxed);
        self.ctrl.init_bitmap.fetch_or(bit, Ordering::Release);
        prefetch_l2_range(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
    }

    pub(crate) fn finish_warm_slot(&self, idx: u8, conn: C) {
        let bit = 1u64 << idx;
        // SAFETY: idx was claimed via claim_empty_slot, so idx < SLOTS_PER_CORE and slot is exclusively ours.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Exclusive busy ownership of uninitialized slot.
        unsafe {
            (*slot.conn.get()).write(conn);
        }
        slot.last_used_sec
            .store(velda_core::clock::coarse_sec(), Ordering::Relaxed);
        self.ctrl.init_bitmap.fetch_or(bit, Ordering::Release);
        prefetch_l3_range(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
        self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
        self.ctrl.ready_bitmap.fetch_or(bit, Ordering::Release);
    }

    #[inline]
    pub(crate) fn release_empty_slot(&self, idx: u8) {
        self.ctrl
            .busy_bitmap
            .fetch_and(!(1u64 << idx), Ordering::Release);
    }

    pub(crate) fn release_healthy_slot(&self, idx: u8) {
        let bit = 1u64 << idx;
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < SLOTS_PER_CORE.
        let slot = unsafe { &*self.slot_ptr(idx) };
        slot.last_used_sec
            .store(velda_core::clock::coarse_sec(), Ordering::Relaxed);
        prefetch_l3_range(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
        self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
        self.ctrl.ready_bitmap.fetch_or(bit, Ordering::Release);
    }

    pub(crate) fn discard_broken_slot(&self, idx: u8) {
        let bit = 1u64 << idx;
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < SLOTS_PER_CORE.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively owned; drop before clearing bitmaps.
        unsafe {
            (*slot.conn.get()).assume_init_drop();
        }
        self.ctrl.init_bitmap.fetch_and(!bit, Ordering::Release);
        self.ctrl.busy_bitmap.fetch_and(!bit, Ordering::Release);
    }

    #[inline]
    pub(crate) fn replace_leased_slot(&self, idx: u8, fresh: C) {
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < SLOTS_PER_CORE.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively owned for in-place replacement.
        unsafe {
            *(*slot.conn.get()).assume_init_mut() = fresh;
        }
        slot.last_used_sec
            .store(velda_core::clock::coarse_sec(), Ordering::Relaxed);
        prefetch_l2_range(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
    }

    #[inline(always)]
    pub(crate) unsafe fn slot_ref(&self, idx: u8) -> &C {
        // SAFETY: Caller proves exclusive busy ownership of initialized idx < SLOTS_PER_CORE.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively leased for the duration of the borrow.
        unsafe { (*slot.conn.get()).assume_init_ref() }
    }

    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn slot_mut(&self, idx: u8) -> &mut C {
        // SAFETY: Caller proves exclusive mutable busy ownership of initialized idx < SLOTS_PER_CORE.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively leased with no aliasing borrows.
        unsafe { (*slot.conn.get()).assume_init_mut() }
    }
}

impl<C> Drop for LaneArena<C> {
    fn drop(&mut self) {
        let mut init = self.ctrl.init_bitmap.load(Ordering::Acquire);
        while init != 0 {
            let tz = init.trailing_zeros() as u8;
            let bit = 1u64 << tz;
            init &= !bit;
            // SAFETY: tz < SLOTS_PER_CORE and &mut self guarantees no live leases remain.
            let slot = unsafe { &*self.slot_ptr(tz) };
            // SAFETY: init_bitmap bit is set and exclusive ownership is held in Drop.
            unsafe {
                (*slot.conn.get()).assume_init_drop();
            }
            self.ctrl.init_bitmap.fetch_and(!bit, Ordering::Release);
        }
    }
}

pub(crate) struct EtpPageArena<C> {
    lanes: Box<[LaneArena<C>]>,
    pub(crate) prewarm_slots: usize,
}

impl<C> fmt::Debug for EtpPageArena<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EtpPageArena")
            .field("lanes", &self.lanes.len())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.prewarm_slots)
            .field("ready_total", &self.ready_count())
            .finish()
    }
}

impl<C> EtpPageArena<C> {
    pub(crate) fn new(prewarm: usize) -> Self {
        Self::with_lanes(prewarm, worker_lane_count())
    }

    pub(crate) fn with_lanes(prewarm: usize, lane_count: usize) -> Self {
        velda_core::clock::init_clock();
        let lane_count = lane_count.max(1);
        let prewarm_slots = prewarm.min(SLOTS_PER_CORE);
        let lanes: Vec<LaneArena<C>> = (0..lane_count).map(|_| LaneArena::new()).collect();
        Self {
            lanes: lanes.into_boxed_slice(),
            prewarm_slots,
        }
    }

    #[inline(always)]
    pub(crate) fn lane_count(&self) -> usize {
        self.lanes.len()
    }

    #[cold]
    #[inline(never)]
    fn lane_wrapped(&self, lane: usize) -> (usize, &LaneArena<C>) {
        let idx = lane % self.lanes.len();
        // SAFETY: `self.lanes.len() >= 1`, so `idx < self.lanes.len()`.
        (idx, unsafe { self.lanes.get_unchecked(idx) })
    }

    #[inline(always)]
    pub(crate) fn lane(&self, lane: usize) -> &LaneArena<C> {
        if lane < self.lanes.len() {
            // SAFETY: Bounds checked above.
            unsafe { self.lanes.get_unchecked(lane) }
        } else {
            self.lane_wrapped(lane).1
        }
    }

    #[inline(always)]
    pub(crate) fn current_lane(&self) -> (u16, &LaneArena<C>) {
        let lane = current_l3_lane();
        if lane < self.lanes.len() {
            // SAFETY: Bounds checked above.
            (lane as u16, unsafe { self.lanes.get_unchecked(lane) })
        } else {
            let (idx, arena) = self.lane_wrapped(lane);
            (idx as u16, arena)
        }
    }

    #[inline]
    pub(crate) fn ready_count(&self) -> usize {
        self.lanes.iter().map(LaneArena::ready_count).sum()
    }

    #[inline]
    pub(crate) fn prewarm_deficit_lane(&self, lane: usize) -> usize {
        if self.prewarm_slots == 0 {
            return 0;
        }
        self.prewarm_slots
            .saturating_sub(self.lane(lane).active_count())
    }

    #[inline]
    pub(crate) fn reclaim_lane(&self, lane: usize, idle_timeout_secs: u64) -> usize {
        self.lane(lane).reclaim_idle_slots(idle_timeout_secs)
    }
}

pub(crate) struct ClaimedSlotGuard<'a, C> {
    lane: &'a LaneArena<C>,
    slot_idx: u8,
}

impl<C> ClaimedSlotGuard<'_, C> {
    #[inline]
    pub(crate) fn commit_leased(self, conn: C) -> u8 {
        let idx = self.slot_idx;
        let lane = self.lane;
        std::mem::forget(self);
        lane.write_leased_slot(idx, conn);
        idx
    }

    #[inline]
    pub(crate) fn commit_warm(self, conn: C) {
        let idx = self.slot_idx;
        let lane = self.lane;
        std::mem::forget(self);
        lane.finish_warm_slot(idx, conn);
    }
}

impl<C> Drop for ClaimedSlotGuard<'_, C> {
    #[inline]
    fn drop(&mut self) {
        self.lane.release_empty_slot(self.slot_idx);
    }
}

macro_rules! define_arena_lease {
    ($lease:ident, $pool:ty, $conn:ty, $connect:ident, |$self_dbg:ident| $id_expr:expr) => {
        pub struct $lease {
            pub pool: std::sync::Arc<$pool>,
            pub(crate) lane: u16,
            pub(crate) slot_idx: u8,
            broken: bool,
        }

        const _: () = assert!(std::mem::size_of::<$lease>() == 16);

        impl std::fmt::Debug for $lease {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let $self_dbg = self;
                f.debug_struct(stringify!($lease))
                    .field("id", &$id_expr)
                    .field("lane", &self.lane)
                    .field("slot_idx", &self.slot_idx)
                    .field("broken", &self.broken)
                    .finish()
            }
        }

        impl std::ops::Deref for $lease {
            type Target = $conn;

            #[inline(always)]
            fn deref(&self) -> &Self::Target {
                // SAFETY: Live lease holds exclusive busy-bitmap ownership of initialized slot_idx on lane.
                unsafe {
                    self.pool
                        .arena
                        .lane(self.lane as usize)
                        .slot_ref(self.slot_idx)
                }
            }
        }

        impl std::ops::DerefMut for $lease {
            #[inline(always)]
            fn deref_mut(&mut self) -> &mut Self::Target {
                // SAFETY: Live &mut lease holds exclusive busy-bitmap ownership of initialized slot_idx on lane.
                unsafe {
                    self.pool
                        .arena
                        .lane(self.lane as usize)
                        .slot_mut(self.slot_idx)
                }
            }
        }

        impl $lease {
            #[inline]
            pub(crate) fn new(pool: std::sync::Arc<$pool>, lane: u16, slot_idx: u8) -> Self {
                Self {
                    pool,
                    lane,
                    slot_idx,
                    broken: false,
                }
            }

            pub async fn reconnect(&mut self) -> Result<(), crate::error::EtpError> {
                self.broken = true;
                let fresh = self.pool.$connect().await?;
                self.pool
                    .arena
                    .lane(self.lane as usize)
                    .replace_leased_slot(self.slot_idx, fresh);
                self.broken = false;
                Ok(())
            }

            #[inline]
            pub fn recreate_in_background(&mut self) {
                self.broken = true;
            }
        }

        impl Drop for $lease {
            fn drop(&mut self) {
                let lane = self.pool.arena.lane(self.lane as usize);
                if !self.broken {
                    lane.release_healthy_slot(self.slot_idx);
                } else {
                    lane.discard_broken_slot(self.slot_idx);
                }
                lane.semaphore.add_permits(1);
            }
        }
    };
}

pub(crate) use define_arena_lease;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_per_core_u64_layout() {
        let arena = EtpPageArena::<u64>::with_lanes(2, 2);
        assert_eq!(arena.lane_count(), 2);
        let l0 = arena.lane(0);
        let l1 = arena.lane(1);
        let p0 = l0.region.as_ptr() as usize;
        let p1 = l1.region.as_ptr() as usize;
        assert_eq!(p0 % PAGE_SIZE, 0);
        assert_eq!(p1 % PAGE_SIZE, 0);
        assert_eq!(l0.region.len_bytes(), PAGE_SIZE);
        assert!(p0 + PAGE_SIZE <= p1 || p1 + PAGE_SIZE <= p0);

        let g_drop = l0.claim_empty_slot().unwrap();
        drop(g_drop);
        assert_eq!(l0.active_count(), 0);

        l0.claim_empty_slot().unwrap().commit_warm(10);
        l0.claim_empty_slot().unwrap().commit_warm(20);
        assert_eq!(l0.ready_count(), 2);
        assert_eq!(l1.ready_count(), 0);
        assert_eq!(arena.prewarm_deficit_lane(0), 0);
        assert_eq!(arena.prewarm_deficit_lane(1), 2);

        let ReadyAcquire::Hit(i0) = l0.try_acquire_ready_slot(60) else {
            panic!("expected slot 0");
        };
        assert_eq!(i0, 0);
        // SAFETY: slot 0 is exclusively acquired above.
        let addr_first = unsafe { l0.slot_ref(i0) as *const u64 as usize };
        l0.release_healthy_slot(i0);

        let ReadyAcquire::Hit(i0_again) = l0.try_acquire_ready_slot(60) else {
            panic!("expected slot 0 reuse");
        };
        // SAFETY: slot 0 is exclusively acquired above.
        assert_eq!(
            unsafe { l0.slot_ref(i0_again) as *const u64 as usize },
            addr_first
        );
        l0.release_healthy_slot(i0_again);
        assert_eq!(l0.ready_count(), 2);

        let mut claimed = Vec::new();
        for _ in 0..SLOTS_PER_CORE {
            if let ReadyAcquire::Hit(idx) = l1.try_acquire_ready_slot(60) {
                claimed.push(idx);
            } else {
                let g = l1.claim_empty_slot().expect("slot within 64");
                claimed.push(g.commit_leased(42));
            }
        }
        assert!(l1.claim_empty_slot().is_none());
        for idx in claimed {
            l1.release_healthy_slot(idx);
        }
        assert_eq!(l1.ready_count(), SLOTS_PER_CORE);
    }
}
