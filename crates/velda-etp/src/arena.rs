use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::cell::UnsafeCell;
use std::fmt;
use std::mem::{MaybeUninit, align_of, size_of};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub(crate) const PAGE_SIZE: usize = 4096;
pub(crate) const MAX_ARENA_SLOTS: usize = 128;
pub(crate) const MAX_BASELINE_SLOTS: usize = MAX_ARENA_SLOTS - 1;
const CONTROL_LINE_BYTES: usize = 64;

#[repr(C, align(64))]
pub(crate) struct ArenaControlLine {
    pub(crate) ready_bitmap: [AtomicU64; 2],
    pub(crate) busy_bitmap: [AtomicU64; 2],
    pub(crate) init_bitmap: [AtomicU64; 2],
    pub(crate) replenishing: AtomicBool,
    _pad: [u8; 15],
}

const _: () = assert!(size_of::<ArenaControlLine>() == 64);
const _: () = assert!(align_of::<ArenaControlLine>() == 64);

#[repr(C, align(64))]
pub(crate) struct ArenaSlot<C> {
    conn: UnsafeCell<MaybeUninit<C>>,
    last_used_sec: UnsafeCell<u64>,
}

const _: () = assert!(size_of::<ArenaSlot<crate::connect::EtpStream>>() == 64);
const _: () = assert!(size_of::<ArenaSlot<tokio::net::UdpSocket>>() == 64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadyAcquire {
    Hit(usize),
    Empty { discarded: bool },
}

#[inline(always)]
fn prefetch_l1_control(ptr: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: x86 prefetch is an architectural hint that never faults or dereferences memory.
    unsafe {
        core::arch::x86_64::_mm_prefetch(ptr as *const i8, core::arch::x86_64::_MM_HINT_T0);
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: AArch64 prfm is an architectural hint that never faults or writes memory.
    unsafe {
        core::arch::asm!(
            "prfm pldl1keep, [{0}]",
            in(reg) ptr,
            options(nostack, preserves_flags, readonly)
        );
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = ptr;
    }
}

#[inline(always)]
fn prefetch_l2_slot(ptr: *const u8, size: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: x86 prefetch is a non-faulting architectural cache hint.
            unsafe {
                core::arch::x86_64::_mm_prefetch(
                    ptr.wrapping_add(offset) as *const i8,
                    core::arch::x86_64::_MM_HINT_T1,
                );
            }
            offset += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: AArch64 prfm is a non-faulting architectural cache hint.
            unsafe {
                let target = ptr.wrapping_add(offset);
                core::arch::asm!(
                    "prfm pldl2keep, [{0}]",
                    in(reg) target,
                    options(nostack, preserves_flags, readonly)
                );
            }
            offset += 64;
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (ptr, size);
    }
}

#[inline(always)]
fn prefetch_l1_slot(ptr: *const u8, size: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: x86 prefetch is a non-faulting architectural cache hint.
            unsafe {
                core::arch::x86_64::_mm_prefetch(
                    ptr.wrapping_add(offset) as *const i8,
                    core::arch::x86_64::_MM_HINT_T0,
                );
            }
            offset += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: AArch64 prfm is a non-faulting architectural cache hint.
            unsafe {
                let target = ptr.wrapping_add(offset);
                core::arch::asm!(
                    "prfm pldl1keep, [{0}]",
                    in(reg) target,
                    options(nostack, preserves_flags, readonly)
                );
            }
            offset += 64;
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (ptr, size);
    }
}

pub(crate) struct EtpPageArena<C> {
    base: NonNull<u8>,
    layout: Layout,
    pub(crate) baseline_slots: usize,
    pub(crate) total_slots: usize,
    pub(crate) page_count: usize,
    replenish_pending: AtomicBool,
    _marker: std::marker::PhantomData<ArenaSlot<C>>,
}

// SAFETY: Slots are transferred exclusively via Acquire/Release atomic bitmaps and C: Send.
unsafe impl<C: Send> Send for EtpPageArena<C> {}
// SAFETY: Concurrent access to slots is serialized by atomic ready/busy/init bitmap ownership.
unsafe impl<C: Send> Sync for EtpPageArena<C> {}

impl<C> fmt::Debug for EtpPageArena<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EtpPageArena")
            .field(
                "arena_ptr",
                &format_args!("0x{:x}", self.base.as_ptr() as usize),
            )
            .field("page_count", &self.page_count)
            .field("byte_len", &self.layout.size())
            .field("baseline_slots", &self.baseline_slots)
            .field("total_slots", &self.total_slots)
            .finish()
    }
}

impl<C> EtpPageArena<C> {
    const SLOTS_OFFSET: usize = if align_of::<ArenaSlot<C>>() > CONTROL_LINE_BYTES {
        align_of::<ArenaSlot<C>>()
    } else {
        CONTROL_LINE_BYTES
    };

    pub(crate) fn new(pool_size: usize) -> Self {
        velda_core::clock::init_clock();
        let baseline_slots = pool_size.clamp(1, MAX_BASELINE_SLOTS);
        let slot_size = size_of::<ArenaSlot<C>>();

        let min_bytes = Self::SLOTS_OFFSET + baseline_slots * slot_size;
        let required_pages = min_bytes.div_ceil(PAGE_SIZE).max(1);
        let total_pages = required_pages + 1;
        let byte_len = total_pages * PAGE_SIZE;

        let raw_slots = (byte_len - Self::SLOTS_OFFSET) / slot_size;
        let total_slots = raw_slots.clamp(baseline_slots + 1, MAX_ARENA_SLOTS);
        debug_assert!(total_slots > baseline_slots);

        let layout =
            Layout::from_size_align(byte_len, PAGE_SIZE).expect("valid 4096-aligned arena layout");
        // SAFETY: layout has non-zero size (total_pages >= 2) and power-of-two PAGE_SIZE alignment.
        let raw_ptr = unsafe { alloc_zeroed(layout) };
        let Some(base) = NonNull::new(raw_ptr) else {
            handle_alloc_error(layout);
        };

        let ctrl_ptr = base.as_ptr() as *mut ArenaControlLine;
        // SAFETY: base is PAGE_SIZE-aligned (>= 64), non-null, and byte_len >= 2 * PAGE_SIZE >= 64.
        unsafe {
            ctrl_ptr.write(ArenaControlLine {
                ready_bitmap: [AtomicU64::new(0), AtomicU64::new(0)],
                busy_bitmap: [AtomicU64::new(0), AtomicU64::new(0)],
                init_bitmap: [AtomicU64::new(0), AtomicU64::new(0)],
                replenishing: AtomicBool::new(false),
                _pad: [0u8; 15],
            });
        }

        Self {
            base,
            layout,
            baseline_slots,
            total_slots,
            page_count: total_pages,
            replenish_pending: AtomicBool::new(false),
            _marker: std::marker::PhantomData,
        }
    }

    #[inline(always)]
    pub(crate) fn control(&self) -> &ArenaControlLine {
        // SAFETY: ArenaControlLine was initialized at base in new() and lives until Drop.
        unsafe { &*(self.base.as_ptr() as *const ArenaControlLine) }
    }

    #[inline(always)]
    unsafe fn slot_ptr(&self, idx: usize) -> *mut ArenaSlot<C> {
        debug_assert!(idx < self.total_slots);
        // SAFETY: Caller guarantees idx < total_slots, and layout covers SLOTS_OFFSET + total_slots * size_of::<ArenaSlot<C>>().
        unsafe {
            if size_of::<ArenaSlot<C>>() == 64 && Self::SLOTS_OFFSET == 64 {
                self.base.as_ptr().add(idx << 6).add(64) as *mut ArenaSlot<C>
            } else {
                let slots_base = self.base.as_ptr().add(Self::SLOTS_OFFSET) as *mut ArenaSlot<C>;
                slots_base.add(idx)
            }
        }
    }

    #[inline(always)]
    fn word_mask(limit: usize, word: usize) -> u64 {
        let start = word * 64;
        if limit <= start {
            return 0;
        }
        let bits = (limit - start).min(64);
        if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        }
    }

    #[inline]
    pub(crate) fn ready_count(&self) -> usize {
        let ctrl = self.control();
        let w0 = ctrl.ready_bitmap[0].load(Ordering::Relaxed).count_ones() as usize;
        let w1 = ctrl.ready_bitmap[1].load(Ordering::Relaxed).count_ones() as usize;
        w0 + w1
    }

    #[inline]
    pub(crate) fn baseline_active_count(&self) -> usize {
        let ctrl = self.control();
        let mut total = 0usize;
        for w in 0..2 {
            let mask = Self::word_mask(self.baseline_slots, w);
            if mask == 0 {
                continue;
            }
            let active = (ctrl.ready_bitmap[w].load(Ordering::Acquire)
                | ctrl.busy_bitmap[w].load(Ordering::Acquire)
                | ctrl.init_bitmap[w].load(Ordering::Acquire))
                & mask;
            total += active.count_ones() as usize;
        }
        total
    }

    pub(crate) fn try_acquire_ready_slot(&self, idle_timeout_secs: u64) -> ReadyAcquire {
        prefetch_l1_control(self.base.as_ptr());
        let ctrl = self.control();
        let mut discarded = false;

        'scan: loop {
            let mut saw_any = false;
            for w in 0..2 {
                let valid_mask = Self::word_mask(self.total_slots, w);
                if valid_mask == 0 {
                    continue;
                }
                let mut bits = ctrl.ready_bitmap[w].load(Ordering::Acquire) & valid_mask;
                while bits != 0 {
                    saw_any = true;
                    let tz = bits.trailing_zeros() as usize;
                    let bit = 1u64 << tz;
                    bits &= !bit;

                    let prev = ctrl.ready_bitmap[w].fetch_and(!bit, Ordering::Acquire);
                    if (prev & bit) == 0 {
                        continue;
                    }

                    ctrl.busy_bitmap[w].fetch_or(bit, Ordering::Relaxed);
                    let idx = w * 64 + tz;
                    // SAFETY: idx < total_slots because bit came from valid_mask.
                    let slot = unsafe { &*self.slot_ptr(idx) };
                    prefetch_l1_slot(
                        slot as *const ArenaSlot<C> as *const u8,
                        size_of::<ArenaSlot<C>>(),
                    );

                    // SAFETY: Clearing ready_bitmap with Acquire grants exclusive access to slot.
                    let last_used = unsafe { *slot.last_used_sec.get() };
                    let now = velda_core::clock::coarse_sec();
                    if now.saturating_sub(last_used) > idle_timeout_secs {
                        // SAFETY: Slot was ready (hence initialized) and exclusively owned by us.
                        unsafe {
                            (*slot.conn.get()).assume_init_drop();
                        }
                        ctrl.init_bitmap[w].fetch_and(!bit, Ordering::Release);
                        ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
                        discarded = true;
                        continue 'scan;
                    }

                    return ReadyAcquire::Hit(idx);
                }
            }
            if !saw_any {
                break;
            }
        }

        ReadyAcquire::Empty { discarded }
    }

    pub(crate) fn claim_empty_slot(&self, allow_spare: bool) -> Option<ClaimedSlotGuard<'_, C>> {
        prefetch_l1_control(self.base.as_ptr());
        let ctrl = self.control();
        let limit = if allow_spare {
            self.total_slots
        } else {
            self.baseline_slots
        };

        for w in 0..2 {
            let limit_mask = Self::word_mask(limit, w);
            if limit_mask == 0 {
                continue;
            }
            loop {
                let occupied = ctrl.init_bitmap[w].load(Ordering::Acquire)
                    | ctrl.busy_bitmap[w].load(Ordering::Acquire)
                    | ctrl.ready_bitmap[w].load(Ordering::Acquire);
                let mut free = (!occupied) & limit_mask;
                if free == 0 {
                    break;
                }
                while free != 0 {
                    let tz = free.trailing_zeros() as usize;
                    let bit = 1u64 << tz;
                    free &= !bit;

                    let prev_busy = ctrl.busy_bitmap[w].fetch_or(bit, Ordering::Acquire);
                    if (prev_busy & bit) != 0 {
                        continue;
                    }

                    let still_occupied = (ctrl.init_bitmap[w].load(Ordering::Acquire)
                        | ctrl.ready_bitmap[w].load(Ordering::Acquire))
                        & bit;
                    if still_occupied != 0 {
                        ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
                        continue;
                    }

                    return Some(ClaimedSlotGuard {
                        arena: self,
                        slot_idx: w * 64 + tz,
                    });
                }
            }
        }

        None
    }

    pub(crate) fn write_leased_slot(&self, idx: usize, conn: C) {
        let w = (idx >> 6) & 1;
        let bit = 1u64 << (idx & 63);
        let ctrl = self.control();
        // SAFETY: idx was claimed via claim_empty_slot, so idx < total_slots and slot is exclusively ours.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Exclusive busy ownership of uninitialized slot.
        unsafe {
            (*slot.conn.get()).write(conn);
            *slot.last_used_sec.get() = velda_core::clock::coarse_sec();
        }
        ctrl.init_bitmap[w].fetch_or(bit, Ordering::Release);
        prefetch_l1_slot(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
    }

    pub(crate) fn finish_warm_slot(&self, idx: usize, conn: C) {
        let w = (idx >> 6) & 1;
        let bit = 1u64 << (idx & 63);
        let ctrl = self.control();
        // SAFETY: idx was claimed via claim_empty_slot, so idx < total_slots and slot is exclusively ours.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Exclusive busy ownership of uninitialized slot.
        unsafe {
            (*slot.conn.get()).write(conn);
            *slot.last_used_sec.get() = velda_core::clock::coarse_sec();
        }
        ctrl.init_bitmap[w].fetch_or(bit, Ordering::Release);
        prefetch_l2_slot(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
        ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
        ctrl.ready_bitmap[w].fetch_or(bit, Ordering::Release);
    }

    #[inline]
    pub(crate) fn release_empty_slot(&self, idx: usize) {
        let w = (idx >> 6) & 1;
        let bit = 1u64 << (idx & 63);
        self.control().busy_bitmap[w].fetch_and(!bit, Ordering::Release);
    }

    pub(crate) fn release_healthy_slot(&self, idx: usize) {
        let w = (idx >> 6) & 1;
        let bit = 1u64 << (idx & 63);
        let ctrl = self.control();
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < total_slots.
        let slot = unsafe { &*self.slot_ptr(idx) };

        if idx < self.baseline_slots {
            // SAFETY: Exclusive leased ownership before releasing to ready_bitmap.
            unsafe {
                *slot.last_used_sec.get() = velda_core::clock::coarse_sec();
            }
            prefetch_l2_slot(
                slot as *const ArenaSlot<C> as *const u8,
                size_of::<ArenaSlot<C>>(),
            );
            ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
            ctrl.ready_bitmap[w].fetch_or(bit, Ordering::Release);
        } else {
            // SAFETY: Spare-page slot is initialized and exclusively owned; drop before clearing bitmaps.
            unsafe {
                (*slot.conn.get()).assume_init_drop();
            }
            ctrl.init_bitmap[w].fetch_and(!bit, Ordering::Release);
            ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
        }
    }

    pub(crate) fn discard_broken_slot(&self, idx: usize) {
        let w = (idx >> 6) & 1;
        let bit = 1u64 << (idx & 63);
        let ctrl = self.control();
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < total_slots.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively owned; drop before clearing bitmaps.
        unsafe {
            (*slot.conn.get()).assume_init_drop();
        }
        ctrl.init_bitmap[w].fetch_and(!bit, Ordering::Release);
        ctrl.busy_bitmap[w].fetch_and(!bit, Ordering::Release);
    }

    #[inline]
    pub(crate) fn replace_leased_slot(&self, idx: usize, fresh: C) {
        // SAFETY: Caller holds exclusive leased ownership of initialized idx < total_slots.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively owned for in-place replacement.
        unsafe {
            *(*slot.conn.get()).assume_init_mut() = fresh;
            *slot.last_used_sec.get() = velda_core::clock::coarse_sec();
        }
        prefetch_l1_slot(
            slot as *const ArenaSlot<C> as *const u8,
            size_of::<ArenaSlot<C>>(),
        );
    }

    #[inline(always)]
    pub(crate) unsafe fn slot_ref(&self, idx: usize) -> &C {
        // SAFETY: Caller proves exclusive busy ownership of initialized idx < total_slots.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively leased for the duration of the borrow.
        unsafe { (*slot.conn.get()).assume_init_ref() }
    }

    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn slot_mut(&self, idx: usize) -> &mut C {
        // SAFETY: Caller proves exclusive mutable busy ownership of initialized idx < total_slots.
        let slot = unsafe { &*self.slot_ptr(idx) };
        // SAFETY: Slot is initialized and exclusively leased with no aliasing borrows.
        unsafe { (*slot.conn.get()).assume_init_mut() }
    }

    #[inline]
    pub(crate) fn try_begin_replenish(&self) -> bool {
        self.replenish_pending.store(true, Ordering::Release);
        self.control()
            .replenishing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    #[inline]
    pub(crate) fn clear_replenish_pending(&self) {
        self.replenish_pending.store(false, Ordering::Release);
    }

    #[inline]
    pub(crate) fn try_finish_replenish(&self) -> bool {
        if self.replenish_pending.load(Ordering::Acquire) {
            return false;
        }
        self.control().replenishing.store(false, Ordering::Release);
        if self.replenish_pending.swap(false, Ordering::AcqRel)
            && self
                .control()
                .replenishing
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            return false;
        }
        true
    }

    #[inline]
    pub(crate) fn abort_replenish(&self) {
        self.control().replenishing.store(false, Ordering::Release);
    }
}

impl<C> Drop for EtpPageArena<C> {
    fn drop(&mut self) {
        let ctrl = self.control();
        for idx in 0..self.total_slots {
            let w = (idx >> 6) & 1;
            let bit = 1u64 << (idx & 63);
            if (ctrl.init_bitmap[w].load(Ordering::Acquire) & bit) != 0 {
                // SAFETY: idx < total_slots and &mut self guarantees no live leases remain.
                let slot = unsafe { &*self.slot_ptr(idx) };
                // SAFETY: init_bitmap bit is set and exclusive ownership is held in Drop.
                unsafe {
                    (*slot.conn.get()).assume_init_drop();
                }
                ctrl.init_bitmap[w].fetch_and(!bit, Ordering::Release);
            }
        }
        // SAFETY: base was allocated with self.layout via alloc_zeroed in new().
        unsafe {
            dealloc(self.base.as_ptr(), self.layout);
        }
    }
}

pub(crate) struct ClaimedSlotGuard<'a, C> {
    arena: &'a EtpPageArena<C>,
    slot_idx: usize,
}

impl<C> ClaimedSlotGuard<'_, C> {
    #[inline]
    pub(crate) fn commit_leased(self, conn: C) -> usize {
        let idx = self.slot_idx;
        let arena = self.arena;
        std::mem::forget(self);
        arena.write_leased_slot(idx, conn);
        idx
    }

    #[inline]
    pub(crate) fn commit_warm(self, conn: C) {
        let idx = self.slot_idx;
        let arena = self.arena;
        std::mem::forget(self);
        arena.finish_warm_slot(idx, conn);
    }
}

impl<C> Drop for ClaimedSlotGuard<'_, C> {
    #[inline]
    fn drop(&mut self) {
        self.arena.release_empty_slot(self.slot_idx);
    }
}

macro_rules! define_arena_lease {
    ($lease:ident, $pool:ty, $conn:ty, $connect:ident, |$self_dbg:ident| $id_expr:expr) => {
        pub struct $lease {
            pub pool: std::sync::Arc<$pool>,
            pub(crate) slot_idx: usize,
            broken: bool,
        }

        const _: () = assert!(std::mem::size_of::<$lease>() == 24);

        impl std::fmt::Debug for $lease {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let $self_dbg = self;
                f.debug_struct(stringify!($lease))
                    .field("id", &$id_expr)
                    .field("slot_idx", &self.slot_idx)
                    .field("broken", &self.broken)
                    .finish()
            }
        }

        impl std::ops::Deref for $lease {
            type Target = $conn;

            #[inline(always)]
            fn deref(&self) -> &Self::Target {
                // SAFETY: Live lease holds exclusive busy-bitmap ownership of initialized slot_idx.
                unsafe { self.pool.arena.slot_ref(self.slot_idx) }
            }
        }

        impl std::ops::DerefMut for $lease {
            #[inline(always)]
            fn deref_mut(&mut self) -> &mut Self::Target {
                // SAFETY: Live &mut lease holds exclusive busy-bitmap ownership of initialized slot_idx.
                unsafe { self.pool.arena.slot_mut(self.slot_idx) }
            }
        }

        impl $lease {
            #[inline]
            pub(crate) fn new(pool: std::sync::Arc<$pool>, slot_idx: usize) -> Self {
                Self {
                    pool,
                    slot_idx,
                    broken: false,
                }
            }

            pub async fn reconnect(&mut self) -> Result<(), crate::error::EtpError> {
                self.broken = true;
                let fresh = self.pool.$connect().await?;
                self.pool.arena.replace_leased_slot(self.slot_idx, fresh);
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
                if !self.broken {
                    self.pool.arena.release_healthy_slot(self.slot_idx);
                } else {
                    self.pool.arena.discard_broken_slot(self.slot_idx);
                    if self.slot_idx < self.pool.arena.baseline_slots {
                        self.pool.trigger_replenish();
                    }
                }
                self.pool.semaphore.add_permits(1);
            }
        }
    };
}

pub(crate) use define_arena_lease;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_layout_and_burst() {
        let a1 = EtpPageArena::<u64>::new(2);
        let a2 = EtpPageArena::<u64>::new(2);
        let p1 = a1.base.as_ptr() as usize;
        let p2 = a2.base.as_ptr() as usize;
        assert_eq!(p1 % PAGE_SIZE, 0);
        assert_eq!(p2 % PAGE_SIZE, 0);
        assert!(p1 + a1.layout.size() <= p2 || p2 + a2.layout.size() <= p1);
        assert!(a1.total_slots > a1.baseline_slots);

        let g_drop = a1.claim_empty_slot(false).unwrap();
        drop(g_drop);
        assert_eq!(a1.baseline_active_count(), 0);

        a1.claim_empty_slot(false).unwrap().commit_warm(10);
        a1.claim_empty_slot(false).unwrap().commit_warm(20);
        assert_eq!(a1.ready_count(), 2);

        let ReadyAcquire::Hit(i0) = a1.try_acquire_ready_slot(60) else {
            panic!("expected slot 0");
        };
        assert_eq!(i0, 0);
        // SAFETY: slot 0 is exclusively acquired above.
        let addr_first = unsafe { a1.slot_ref(i0) as *const u64 as usize };
        a1.release_healthy_slot(i0);

        let ReadyAcquire::Hit(i0_again) = a1.try_acquire_ready_slot(60) else {
            panic!("expected slot 0 reuse");
        };
        // SAFETY: slot 0 is exclusively acquired above.
        assert_eq!(
            unsafe { a1.slot_ref(i0_again) as *const u64 as usize },
            addr_first
        );

        let ReadyAcquire::Hit(i1) = a1.try_acquire_ready_slot(60) else {
            panic!("expected slot 1");
        };
        let burst = a1.claim_empty_slot(true).unwrap().commit_leased(99);
        assert!(burst >= a1.baseline_slots);
        a1.release_healthy_slot(burst);
        let w = (burst >> 6) & 1;
        assert_eq!(
            a1.control().init_bitmap[w].load(Ordering::Acquire) & (1u64 << (burst & 63)),
            0
        );
        a1.release_healthy_slot(i0_again);
        a1.release_healthy_slot(i1);
        assert_eq!(a1.ready_count(), 2);

        let max_arena = EtpPageArena::<u64>::new(MAX_BASELINE_SLOTS);
        assert_eq!(max_arena.baseline_slots, MAX_BASELINE_SLOTS);
        assert!(max_arena.total_slots > max_arena.baseline_slots);
    }
}
