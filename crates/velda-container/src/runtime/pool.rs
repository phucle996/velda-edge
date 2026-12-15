use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use velda_core::clock::coarse_millis;
use velda_core::worker::{current_core_lane, current_l3_lane, l3_lane_count};

use crate::error::ContainerError;
use crate::runtime::ContainerInstance;

const MAX_CORE_LANES: usize = 256;

#[repr(C, align(64))]
struct WorkerHotDeadline {
    next_expiry_ms: AtomicU64,
    last_retire_epoch: AtomicU64,
    has_hot_slots: AtomicBool,
}

impl WorkerHotDeadline {
    const fn new() -> Self {
        Self {
            next_expiry_ms: AtomicU64::new(0),
            last_retire_epoch: AtomicU64::new(0),
            has_hot_slots: AtomicBool::new(false),
        }
    }
}

static WORKER_HOT_DEADLINES: [WorkerHotDeadline; MAX_CORE_LANES] =
    [const { WorkerHotDeadline::new() }; MAX_CORE_LANES];

#[inline(always)]
fn worker_deadline_slot(core_lane: usize) -> &'static WorkerHotDeadline {
    &WORKER_HOT_DEADLINES[core_lane & (MAX_CORE_LANES - 1)]
}

#[inline(always)]
fn deadline_for(now_ms: u64, idle_ttl_ms: u64) -> u64 {
    if idle_ttl_ms == 0 {
        0
    } else {
        now_ms.saturating_add(idle_ttl_ms).max(1)
    }
}

#[inline(always)]
fn record_hot_slot_deposit(expires_at_ms: u64) {
    let slot = worker_deadline_slot(current_core_lane());
    if expires_at_ms > 0 {
        let cur = slot.next_expiry_ms.load(Ordering::Relaxed);
        if cur == 0 || expires_at_ms < cur {
            slot.next_expiry_ms.store(expires_at_ms, Ordering::Release);
        }
    }
    if !slot.has_hot_slots.load(Ordering::Relaxed) {
        slot.has_hot_slots.store(true, Ordering::Release);
    }
}

struct PoolSlotAllocator {
    next_slot: u16,
    next_gen: u64,
    free: Vec<u16>,
    live_gen: Vec<u64>,
}

static POOL_SLOT_ALLOC: Mutex<PoolSlotAllocator> = Mutex::new(PoolSlotAllocator {
    next_slot: 0,
    next_gen: 1,
    free: Vec::new(),
    live_gen: Vec::new(),
});

static POOL_RETIRE_EPOCH: AtomicU64 = AtomicU64::new(0);

fn alloc_pool_slot() -> Result<(u16, u64), ContainerError> {
    let mut guard = POOL_SLOT_ALLOC.lock().unwrap_or_else(|e| e.into_inner());
    let slot = if let Some(s) = guard.free.pop() {
        s
    } else {
        let s = guard.next_slot;
        guard.next_slot = s.checked_add(1).ok_or_else(|| {
            ContainerError::Config("exceeded u16 container pool slot limit".into())
        })?;
        s
    };
    let generation = guard.next_gen;
    guard.next_gen = generation.wrapping_add(1).max(1);
    let idx = slot as usize;
    if idx >= guard.live_gen.len() {
        guard.live_gen.resize(idx + 1, 0);
    }
    guard.live_gen[idx] = generation;
    Ok((slot, generation))
}

fn free_pool_slot(slot: u16) {
    {
        let mut guard = POOL_SLOT_ALLOC.lock().unwrap_or_else(|e| e.into_inner());
        let idx = slot as usize;
        if idx < guard.live_gen.len() {
            guard.live_gen[idx] = 0;
        }
        guard.free.push(slot);
    }
    POOL_RETIRE_EPOCH.fetch_add(1, Ordering::Release);
}

struct PooledInstance {
    instance: ContainerInstance,
    expires_at_ms: u64,
}

struct HotSlot {
    generation: u64,
    in_use: Arc<AtomicBool>,
    idle: Option<PooledInstance>,
    releases_since_sweep: u8,
}

impl HotSlot {
    fn new(generation: u64) -> Self {
        Self {
            generation,
            in_use: Arc::new(AtomicBool::new(false)),
            idle: None,
            releases_since_sweep: 0,
        }
    }
}

thread_local! {
    static HOT_SLOTS: RefCell<Vec<Option<HotSlot>>> = const { RefCell::new(Vec::new()) };
    static LOCAL_RETIRE_EPOCH: Cell<u64> = const { Cell::new(0) };
}

#[inline(always)]
fn maybe_sweep_retired_hot_slots() {
    let epoch = POOL_RETIRE_EPOCH.load(Ordering::Relaxed);
    LOCAL_RETIRE_EPOCH.with(|cell| {
        if cell.get() != epoch {
            sweep_retired_hot_slots_cold();
            cell.set(epoch);
        }
    });
}

#[cold]
#[inline(never)]
fn sweep_retired_hot_slots_cold() {
    let mut dead: Vec<HotSlot> = Vec::new();
    let mut min_expiry: u64 = 0;
    let mut any_remaining = false;
    HOT_SLOTS.with(|cell| {
        let mut slots = cell.borrow_mut();
        if slots.is_empty() {
            return;
        }
        let guard = POOL_SLOT_ALLOC.lock().unwrap_or_else(|e| e.into_inner());
        for (idx, entry) in slots.iter_mut().enumerate() {
            let live = guard.live_gen.get(idx).copied().unwrap_or(0);
            let retired = entry.as_ref().is_some_and(|slot| {
                slot.generation != live && !slot.in_use.load(Ordering::Acquire)
            });
            if retired {
                if let Some(removed) = entry.take() {
                    dead.push(removed);
                }
                continue;
            }
            if let Some(slot) = entry.as_ref()
                && let Some(ref p) = slot.idle
            {
                any_remaining = true;
                if p.expires_at_ms > 0 && (min_expiry == 0 || p.expires_at_ms < min_expiry) {
                    min_expiry = p.expires_at_ms;
                }
            }
        }
    });
    let w = worker_deadline_slot(current_core_lane());
    w.next_expiry_ms.store(min_expiry, Ordering::Release);
    w.has_hot_slots.store(any_remaining, Ordering::Release);
    w.last_retire_epoch
        .store(POOL_RETIRE_EPOCH.load(Ordering::Acquire), Ordering::Release);
    drop(dead);
}

#[inline(always)]
pub fn needs_hot_slot_sweep(core_lane: usize) -> bool {
    let slot = worker_deadline_slot(core_lane);
    if !slot.has_hot_slots.load(Ordering::Acquire) {
        return false;
    }
    let retire_epoch = POOL_RETIRE_EPOCH.load(Ordering::Acquire);
    if slot.last_retire_epoch.load(Ordering::Relaxed) != retire_epoch {
        return true;
    }
    let next_exp = slot.next_expiry_ms.load(Ordering::Acquire);
    next_exp > 0 && coarse_millis() >= next_exp
}

pub fn sweep_hot_slots_current_thread() -> usize {
    let now_ms = coarse_millis();
    let retire_epoch = POOL_RETIRE_EPOCH.load(Ordering::Acquire);
    let mut dead_slots: Vec<HotSlot> = Vec::new();
    let mut expired_instances: Vec<ContainerInstance> = Vec::new();
    let mut min_expiry: u64 = 0;
    let mut any_remaining = false;

    HOT_SLOTS.with(|cell| {
        let mut slots = cell.borrow_mut();
        if slots.is_empty() {
            return;
        }
        let check_retire = LOCAL_RETIRE_EPOCH.with(|e| e.get() != retire_epoch);
        let live_guard =
            check_retire.then(|| POOL_SLOT_ALLOC.lock().unwrap_or_else(|e| e.into_inner()));
        for (idx, entry) in slots.iter_mut().enumerate() {
            if let Some(ref guard) = live_guard {
                let live = guard.live_gen.get(idx).copied().unwrap_or(0);
                let retired = entry.as_ref().is_some_and(|slot| {
                    slot.generation != live && !slot.in_use.load(Ordering::Acquire)
                });
                if retired {
                    if let Some(removed) = entry.take() {
                        dead_slots.push(removed);
                    }
                    continue;
                }
            }
            let Some(slot) = entry.as_mut() else {
                continue;
            };
            let expired = !slot.in_use.load(Ordering::Acquire)
                && slot
                    .idle
                    .as_ref()
                    .is_some_and(|p| p.expires_at_ms > 0 && now_ms >= p.expires_at_ms);
            if expired && let Some(dead) = slot.idle.take() {
                expired_instances.push(dead.instance);
            }
            if let Some(ref p) = slot.idle {
                any_remaining = true;
                if p.expires_at_ms > 0 && (min_expiry == 0 || p.expires_at_ms < min_expiry) {
                    min_expiry = p.expires_at_ms;
                }
            }
        }
        if check_retire {
            LOCAL_RETIRE_EPOCH.with(|e| e.set(retire_epoch));
        }
    });

    let w = worker_deadline_slot(current_core_lane());
    w.next_expiry_ms.store(min_expiry, Ordering::Release);
    w.has_hot_slots.store(any_remaining, Ordering::Release);
    w.last_retire_epoch.store(retire_epoch, Ordering::Release);

    let count = expired_instances.len() + dead_slots.iter().filter(|s| s.idle.is_some()).count();
    drop(expired_instances);
    drop(dead_slots);
    count
}

struct L3LaneInner {
    active_burst: u32,
    max_burst: u32,
    idle: Vec<PooledInstance>,
}

impl L3LaneInner {
    fn drain_expired(&mut self, now_ms: u64, out: &mut Vec<ContainerInstance>) {
        if self.idle.is_empty() {
            return;
        }
        let mut write = 0usize;
        for read in 0..self.idle.len() {
            let exp = self.idle[read].expires_at_ms;
            if exp > 0 && now_ms >= exp {
                continue;
            }
            if write != read {
                self.idle.swap(write, read);
            }
            write += 1;
        }
        for expired in self.idle.drain(write..) {
            out.push(expired.instance);
        }
    }
}

#[repr(align(64))]
struct L3DomainLane {
    state: Mutex<L3LaneInner>,
}

impl L3DomainLane {
    fn new(max_burst: u32) -> Self {
        Self {
            state: Mutex::new(L3LaneInner {
                active_burst: 0,
                max_burst,
                idle: Vec::with_capacity((max_burst as usize).min(16)),
            }),
        }
    }
}

struct SharedPoolState {
    pool_id: u16,
    generation: u64,
    idle_ttl_ms: u64,
    max_burst: u32,
    lanes: Box<[L3DomainLane]>,
}

impl Drop for SharedPoolState {
    fn drop(&mut self) {
        free_pool_slot(self.pool_id);
    }
}

#[derive(Debug)]
pub enum PoolAcquireError {
    ConcurrencyLimit,
    Instantiate(ContainerError),
}

pub struct ContainerPool {
    shared: Arc<SharedPoolState>,
}

impl ContainerPool {
    pub fn new(max_concurrency: u16, idle_ttl_ms: u64) -> Result<Self, ContainerError> {
        Self::new_with_lanes(l3_lane_count(), max_concurrency, idle_ttl_ms)
    }

    pub fn new_with_lanes(
        l3_lanes: usize,
        max_concurrency: u16,
        idle_ttl_ms: u64,
    ) -> Result<Self, ContainerError> {
        let (pool_id, generation) = alloc_pool_slot()?;
        let lane_count = l3_lanes.max(1);
        let max_burst = (max_concurrency.clamp(1, 64) as u32).saturating_sub(1);
        let lanes: Box<[L3DomainLane]> = (0..lane_count)
            .map(|_| L3DomainLane::new(max_burst))
            .collect();
        Ok(Self {
            shared: Arc::new(SharedPoolState {
                pool_id,
                generation,
                idle_ttl_ms,
                max_burst,
                lanes,
            }),
        })
    }

    #[inline(always)]
    pub fn pool_id(&self) -> u16 {
        self.shared.pool_id
    }

    #[inline(always)]
    fn current_lane_idx(&self) -> usize {
        current_l3_lane() % self.shared.lanes.len()
    }

    pub fn prewarm_current_core(
        &self,
        instantiate: impl FnOnce() -> Result<ContainerInstance, ContainerError>,
    ) -> Result<(), ContainerError> {
        let idx = self.shared.pool_id as usize;
        let generation = self.shared.generation;
        let already_warm = HOT_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if idx >= slots.len() {
                slots.resize_with(idx + 1, || None);
            }
            let needs_init = match slots[idx] {
                Some(ref s) => s.generation != generation,
                None => true,
            };
            if needs_init {
                slots[idx] = Some(HotSlot::new(generation));
            }
            let slot = slots[idx].as_ref().unwrap();
            slot.idle.is_some() || slot.in_use.load(Ordering::Acquire)
        });
        if already_warm {
            return Ok(());
        }
        let inst = instantiate()?;
        let expires_at_ms = deadline_for(coarse_millis(), self.shared.idle_ttl_ms);
        let mut stored = false;
        HOT_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if let Some(Some(slot)) = slots.get_mut(idx)
                && slot.generation == generation
                && slot.idle.is_none()
            {
                slot.idle = Some(PooledInstance {
                    instance: inst,
                    expires_at_ms,
                });
                stored = true;
            }
        });
        if stored {
            record_hot_slot_deposit(expires_at_ms);
        }
        Ok(())
    }

    pub fn with_hot_slot<R>(
        &self,
        instantiate: impl FnOnce() -> Result<ContainerInstance, ContainerError>,
        f: impl FnOnce(&mut ContainerInstance) -> (R, bool),
    ) -> Result<R, ContainerError> {
        maybe_sweep_retired_hot_slots();
        let idx = self.shared.pool_id as usize;
        let generation = self.shared.generation;
        let mut instance = HOT_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if idx >= slots.len() {
                slots.resize_with(idx + 1, || None);
            }
            let needs_init = match slots[idx] {
                Some(ref s) => s.generation != generation,
                None => true,
            };
            if needs_init {
                slots[idx] = Some(HotSlot::new(generation));
            }
            slots[idx].as_mut().unwrap().idle.take().map(|p| p.instance)
        });

        if instance.is_none() {
            let lane_idx = self.current_lane_idx();
            let popped = {
                let mut inner = self.shared.lanes[lane_idx]
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                inner.idle.pop().map(|p| p.instance)
            };
            instance = match popped {
                Some(i) => Some(i),
                None => Some(instantiate()?),
            };
        }

        let mut inst = instance.unwrap();
        let (out, keep) = f(&mut inst);
        if keep {
            let expires_at_ms = deadline_for(coarse_millis(), self.shared.idle_ttl_ms);
            let mut stored = false;
            HOT_SLOTS.with(|cell| {
                let mut slots = cell.borrow_mut();
                if let Some(Some(slot)) = slots.get_mut(idx)
                    && slot.generation == generation
                    && slot.idle.is_none()
                {
                    slot.idle = Some(PooledInstance {
                        instance: inst,
                        expires_at_ms,
                    });
                    stored = true;
                }
            });
            if stored {
                record_hot_slot_deposit(expires_at_ms);
            }
        } else {
            drop(inst);
        }
        Ok(out)
    }

    pub fn acquire(
        &self,
        instantiate: impl FnOnce() -> Result<ContainerInstance, ContainerError>,
    ) -> Result<ContainerLease, PoolAcquireError> {
        maybe_sweep_retired_hot_slots();
        let idx = self.shared.pool_id as usize;
        let generation = self.shared.generation;
        let lane_idx = self.current_lane_idx();

        let hot_attempt = HOT_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if idx >= slots.len() {
                slots.resize_with(idx + 1, || None);
            }
            let needs_init = match slots[idx] {
                Some(ref s) => s.generation != generation,
                None => true,
            };
            if needs_init {
                slots[idx] = Some(HotSlot::new(generation));
            }
            let slot = slots[idx].as_mut().unwrap();
            if !slot.in_use.load(Ordering::Acquire) {
                slot.in_use.store(true, Ordering::Release);
                let existing = slot.idle.take().map(|p| p.instance);
                Some((Arc::clone(&slot.in_use), existing))
            } else {
                None
            }
        });

        if let Some((hot_flag, existing)) = hot_attempt {
            let instance = match existing {
                Some(i) => i,
                None => {
                    let from_l3 = if self.shared.max_burst > 0 {
                        let mut inner = self.shared.lanes[lane_idx]
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        inner.idle.pop().map(|p| p.instance)
                    } else {
                        None
                    };
                    match from_l3 {
                        Some(i) => i,
                        None => match instantiate() {
                            Ok(i) => i,
                            Err(e) => {
                                hot_flag.store(false, Ordering::Release);
                                return Err(PoolAcquireError::Instantiate(e));
                            }
                        },
                    }
                }
            };
            return Ok(ContainerLease {
                shared: Arc::clone(&self.shared),
                l3_lane: lane_idx,
                hot_flag: Some(hot_flag),
                owner_thread: std::thread::current().id(),
                instance: Some(instance),
                completed: false,
            });
        }

        if self.shared.max_burst == 0 {
            return Err(PoolAcquireError::ConcurrencyLimit);
        }

        let from_l3 = {
            let mut inner = self.shared.lanes[lane_idx]
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if inner.active_burst >= inner.max_burst {
                return Err(PoolAcquireError::ConcurrencyLimit);
            }
            inner.active_burst += 1;
            inner.idle.pop().map(|p| p.instance)
        };

        let instance = match from_l3 {
            Some(i) => i,
            None => match instantiate() {
                Ok(i) => i,
                Err(e) => {
                    let mut inner = self.shared.lanes[lane_idx]
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    inner.active_burst = inner.active_burst.saturating_sub(1);
                    return Err(PoolAcquireError::Instantiate(e));
                }
            },
        };

        Ok(ContainerLease {
            shared: Arc::clone(&self.shared),
            l3_lane: lane_idx,
            hot_flag: None,
            owner_thread: std::thread::current().id(),
            instance: Some(instance),
            completed: false,
        })
    }

    pub fn evict_l3_lane(&self, l3_lane: usize, now_ms: u64) -> usize {
        if self.shared.idle_ttl_ms == 0 || self.shared.lanes.is_empty() {
            return 0;
        }
        let lane_idx = l3_lane % self.shared.lanes.len();
        let mut evicted: Vec<ContainerInstance> = Vec::new();
        {
            let mut inner = self.shared.lanes[lane_idx]
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            inner.drain_expired(now_ms, &mut evicted);
        }
        let count = evicted.len();
        drop(evicted);
        count
    }

    pub fn reclaim_idle_current_core(&self, now_ms: u64) -> usize {
        let idle_ttl_ms = self.shared.idle_ttl_ms;
        if idle_ttl_ms == 0 {
            return 0;
        }
        let idx = self.shared.pool_id as usize;
        let generation = self.shared.generation;
        let mut evicted: Vec<ContainerInstance> = Vec::new();
        maybe_sweep_retired_hot_slots();

        HOT_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if let Some(Some(slot)) = slots.get_mut(idx)
                && slot.generation == generation
                && !slot.in_use.load(Ordering::Acquire)
                && let Some(ref p) = slot.idle
                && p.expires_at_ms > 0
                && now_ms >= p.expires_at_ms
                && let Some(dead) = slot.idle.take()
            {
                evicted.push(dead.instance);
            }
        });

        let lane_idx = self.current_lane_idx();
        {
            let mut inner = self.shared.lanes[lane_idx]
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            inner.drain_expired(now_ms, &mut evicted);
        }

        let count = evicted.len();
        drop(evicted);
        count
    }
}

pub struct ContainerLease {
    shared: Arc<SharedPoolState>,
    l3_lane: usize,
    hot_flag: Option<Arc<AtomicBool>>,
    owner_thread: ThreadId,
    instance: Option<ContainerInstance>,
    completed: bool,
}

impl ContainerLease {
    #[inline(always)]
    pub fn instance_mut(&mut self) -> &mut ContainerInstance {
        self.instance
            .as_mut()
            .expect("ContainerLease instance already taken")
    }

    #[inline(always)]
    pub fn mark_completed(&mut self) {
        self.completed = true;
    }
}

impl Drop for ContainerLease {
    fn drop(&mut self) {
        let mut inst = if self.completed {
            self.instance.take()
        } else {
            drop(self.instance.take());
            None
        };
        let now_ms = coarse_millis();
        let idx = self.shared.pool_id as usize;
        let generation = self.shared.generation;
        let idle_ttl_ms = self.shared.idle_ttl_ms;
        let expires_at_ms = deadline_for(now_ms, idle_ttl_ms);
        let mut to_drop: Vec<ContainerInstance> = Vec::new();

        if let Some(hot_flag) = self.hot_flag.take() {
            let same_thread = std::thread::current().id() == self.owner_thread;
            let mut should_sweep_l3 = false;
            let mut stored_hot = false;
            if same_thread {
                HOT_SLOTS.with(|cell| {
                    let mut slots = cell.borrow_mut();
                    if let Some(Some(slot)) = slots.get_mut(idx)
                        && slot.generation == generation
                    {
                        if let Some(i) = inst.take() {
                            stored_hot = true;
                            if let Some(prev) = slot.idle.replace(PooledInstance {
                                instance: i,
                                expires_at_ms,
                            }) {
                                to_drop.push(prev.instance);
                            }
                        }
                        slot.releases_since_sweep = slot.releases_since_sweep.wrapping_add(1);
                        should_sweep_l3 = slot.releases_since_sweep.is_multiple_of(32);
                    }
                });
            }
            hot_flag.store(false, Ordering::Release);
            if stored_hot {
                record_hot_slot_deposit(expires_at_ms);
            }

            if let Some(i) = inst.take() {
                let mut inner = self.shared.lanes[self.l3_lane]
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                inner.drain_expired(now_ms, &mut to_drop);
                if (inner.idle.len() as u32) < inner.max_burst {
                    inner.idle.push(PooledInstance {
                        instance: i,
                        expires_at_ms,
                    });
                } else {
                    to_drop.push(i);
                }
            } else if should_sweep_l3
                && idle_ttl_ms > 0
                && let Ok(mut inner) = self.shared.lanes[self.l3_lane].state.try_lock()
            {
                inner.drain_expired(now_ms, &mut to_drop);
            }

            drop(to_drop);
            return;
        }

        if let Some(i) = inst.take() {
            let mut promoted_hot = false;
            let promoted = HOT_SLOTS.with(|cell| {
                let mut slots = cell.borrow_mut();
                if let Some(Some(slot)) = slots.get_mut(idx)
                    && slot.generation == generation
                    && !slot.in_use.load(Ordering::Acquire)
                    && slot.idle.is_none()
                {
                    slot.idle = Some(PooledInstance {
                        instance: i,
                        expires_at_ms,
                    });
                    promoted_hot = true;
                    return None;
                }
                Some(i)
            });
            if promoted_hot {
                record_hot_slot_deposit(expires_at_ms);
            }
            inst = promoted;
        }

        {
            let mut inner = self.shared.lanes[self.l3_lane]
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            inner.active_burst = inner.active_burst.saturating_sub(1);
            inner.drain_expired(now_ms, &mut to_drop);
            if let Some(i) = inst.take() {
                if (inner.idle.len() as u32) < inner.max_burst {
                    inner.idle.push(PooledInstance {
                        instance: i,
                        expires_at_ms,
                    });
                } else {
                    to_drop.push(i);
                }
            }
        }

        drop(to_drop);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use velda_core::worker::{CORE_ROLE_HYBRID, WorkerLaneContext, set_worker_lane_context};

    use super::*;
    use crate::limits::ContainerLimits;
    use crate::runtime::ContainerImage;

    fn minimal_image() -> ContainerImage {
        use crate::abi::meta::push_uleb128;
        fn sec(id: u8, body: &[u8]) -> Vec<u8> {
            let mut out = vec![id];
            push_uleb128(&mut out, body.len());
            out.extend_from_slice(body);
            out
        }
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // Types: 0: () -> i32, 1: (i32) -> i32
        wasm.extend_from_slice(&sec(1, &[2, 0x60, 0, 1, 0x7F, 0x60, 1, 0x7F, 1, 0x7F]));
        // Functions: 3 funcs (type 0, type 0, type 1)
        wasm.extend_from_slice(&sec(3, &[3, 0, 0, 1]));
        // Memory: 1 page
        wasm.extend_from_slice(&sec(5, &[1, 0, 1]));
        // Exports: memory, velda_arena_ptr(0), velda_arena_len(1), velda_handle(2)
        let mut exps = vec![4u8];
        for (name, kind, idx) in [
            ("memory", 0x02u8, 0u8),
            ("velda_arena_ptr", 0x00, 0),
            ("velda_arena_len", 0x00, 1),
            ("velda_handle", 0x00, 2),
        ] {
            push_uleb128(&mut exps, name.len());
            exps.extend_from_slice(name.as_bytes());
            exps.push(kind);
            exps.push(idx);
        }
        wasm.extend_from_slice(&sec(7, &exps));
        // Code: ptr=1024, len=32768, handle=0
        let b0 = [0x00u8, 0x41, 0x80, 0x08, 0x0B];
        let b1 = [0x00u8, 0x41, 0x80, 0x80, 0x02, 0x0B];
        let b2 = [0x00u8, 0x41, 0x00, 0x0B];
        let mut code = vec![3u8];
        for b in [&b0[..], &b1[..], &b2[..]] {
            push_uleb128(&mut code, b.len());
            code.extend_from_slice(b);
        }
        wasm.extend_from_slice(&sec(10, &code));
        ContainerImage::from_wasm_serverless(&wasm, ContainerLimits::default(), 0).unwrap()
    }

    #[test]
    fn hot_slot_l3_burst_and_ttl() {
        let img = minimal_image();
        let pool = ContainerPool::new_with_lanes(2, 2, 100).unwrap();
        let creates = AtomicUsize::new(0);
        let mk = || {
            creates.fetch_add(1, Ordering::Relaxed);
            img.instantiate()
        };

        set_worker_lane_context(WorkerLaneContext {
            core_lane: 0,
            core_id: 0,
            l3_domain: 0,
            l3_lane: 0,
            is_l3_lane_leader: true,
            core_role: CORE_ROLE_HYBRID,
        });

        {
            let mut l1 = pool.acquire(mk).unwrap();
            l1.mark_completed();
        }
        {
            let mut l1_reuse = pool.acquire(mk).unwrap();
            l1_reuse.mark_completed();
        }
        assert_eq!(creates.load(Ordering::Relaxed), 1);

        let mut l1 = pool.acquire(mk).unwrap();
        let mut l2 = pool.acquire(mk).unwrap();
        assert!(matches!(
            pool.acquire(mk),
            Err(PoolAcquireError::ConcurrencyLimit)
        ));
        assert_eq!(creates.load(Ordering::Relaxed), 2);

        l1.mark_completed();
        l2.mark_completed();
        drop(l1);
        drop(l2);

        let far_future = coarse_millis().saturating_add(10_000);
        assert_eq!(pool.reclaim_idle_current_core(far_future), 2);
        assert_eq!(pool.reclaim_idle_current_core(far_future), 0);
    }

    #[test]
    fn l3_domain_sharing_and_cross_thread_drop() {
        let img = Arc::new(minimal_image());
        let pool = Arc::new(ContainerPool::new_with_lanes(2, 3, 60_000).unwrap());
        let creates = Arc::new(AtomicUsize::new(0));

        let p1 = Arc::clone(&pool);
        let i1 = Arc::clone(&img);
        let c1 = Arc::clone(&creates);
        let lease_from_t1 = std::thread::spawn(move || {
            set_worker_lane_context(WorkerLaneContext {
                core_lane: 0,
                core_id: 0,
                l3_domain: 0,
                l3_lane: 0,
                is_l3_lane_leader: true,
                core_role: CORE_ROLE_HYBRID,
            });
            let mut hot = p1
                .acquire(|| {
                    c1.fetch_add(1, Ordering::Relaxed);
                    i1.instantiate()
                })
                .unwrap();
            let mut burst = p1
                .acquire(|| {
                    c1.fetch_add(1, Ordering::Relaxed);
                    i1.instantiate()
                })
                .unwrap();
            burst.mark_completed();
            drop(burst);
            hot.mark_completed();
            hot
        })
        .join()
        .unwrap();

        assert_eq!(creates.load(Ordering::Relaxed), 2);

        // Drop Thread 1's hot-slot lease on main thread: instance returns to L3 lane 0.
        drop(lease_from_t1);

        // Sibling thread on SAME L3 lane 0 reuses warm instances from L3 pool (0 new instantiations).
        let p2 = Arc::clone(&pool);
        let i2 = Arc::clone(&img);
        let c2 = Arc::clone(&creates);
        std::thread::spawn(move || {
            set_worker_lane_context(WorkerLaneContext {
                core_lane: 1,
                core_id: 1,
                l3_domain: 0,
                l3_lane: 0,
                is_l3_lane_leader: false,
                core_role: CORE_ROLE_HYBRID,
            });
            let mut a = p2
                .acquire(|| {
                    c2.fetch_add(1, Ordering::Relaxed);
                    i2.instantiate()
                })
                .unwrap();
            let mut b = p2
                .acquire(|| {
                    c2.fetch_add(1, Ordering::Relaxed);
                    i2.instantiate()
                })
                .unwrap();
            a.mark_completed();
            b.mark_completed();
        })
        .join()
        .unwrap();
        assert_eq!(creates.load(Ordering::Relaxed), 2);

        // Thread on DIFFERENT L3 lane 1 is isolated and instantiates its own local instance.
        let p3 = Arc::clone(&pool);
        let i3 = Arc::clone(&img);
        let c3 = Arc::clone(&creates);
        std::thread::spawn(move || {
            set_worker_lane_context(WorkerLaneContext {
                core_lane: 8,
                core_id: 8,
                l3_domain: 1,
                l3_lane: 1,
                is_l3_lane_leader: true,
                core_role: CORE_ROLE_HYBRID,
            });
            let mut a = p3
                .acquire(|| {
                    c3.fetch_add(1, Ordering::Relaxed);
                    i3.instantiate()
                })
                .unwrap();
            a.mark_completed();
        })
        .join()
        .unwrap();
        assert_eq!(creates.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn scale_to_zero_countdown() {
        velda_core::clock::init_clock();
        let img = minimal_image();
        std::thread::spawn(move || {
            velda_core::worker::set_worker_lane_context(velda_core::worker::WorkerLaneContext {
                core_lane: 77,
                core_id: 0,
                l3_domain: 0,
                l3_lane: 0,
                is_l3_lane_leader: true,
                core_role: velda_core::worker::CORE_ROLE_HYBRID,
            });
            let pool = ContainerPool::new_with_lanes(1, 2, 250).unwrap();
            {
                let mut lease = pool.acquire(|| img.instantiate()).unwrap();
                lease.mark_completed();
            }
            assert!(!needs_hot_slot_sweep(77));
            std::thread::sleep(std::time::Duration::from_millis(360));
            assert!(needs_hot_slot_sweep(77));
            assert_eq!(sweep_hot_slots_current_thread(), 1);
            assert!(!needs_hot_slot_sweep(77));

            {
                let mut lease = pool.acquire(|| img.instantiate()).unwrap();
                lease.mark_completed();
            }
            drop(pool);
            assert!(needs_hot_slot_sweep(77));
            assert_eq!(sweep_hot_slots_current_thread(), 1);
            assert!(!needs_hot_slot_sweep(77));
        })
        .join()
        .unwrap();
    }
}
