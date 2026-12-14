use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};

use tokio::sync::Notify;

use crate::auth::{AiKeyEntry, TokenLimit};
use crate::error::OpenAiErrorKind;
use crate::{WINDOW_5H_SECS, WINDOW_7D_SECS};

const UNINITIALIZED_BUCKET: u64 = u64::MAX;
const UNLIMITED_BUCKET: u64 = u64::MAX - 1;
const MAX_DELTA_STEP: u64 = (i64::MAX / 4) as u64;

const SMALL_FULL_BATCH: i64 = 4_096;
const MAX_MICRO_SLICE: i64 = 16_384;
const BATCH_DIVISOR: i64 = 4;

const FLAG_HYDRATED: u8 = 1 << 0;
const FLAG_GLOBAL_EXHAUSTED: u8 = 1 << 1;
const FLAG_EXHAUSTED_ON_EMPTY: u8 = 1 << 2;
const FLAG_REFILL_REQUESTED: u8 = 1 << 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WindowKind {
    FiveHour = 1,
    SevenDay = 2,
}

impl WindowKind {
    #[inline(always)]
    pub const fn window_secs(self) -> u64 {
        match self {
            Self::FiveHour => WINDOW_5H_SECS,
            Self::SevenDay => WINDOW_7D_SECS,
        }
    }

    #[inline(always)]
    pub const fn ttl_secs(self) -> u64 {
        self.window_secs() + 60
    }

    #[inline(always)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FiveHour => "5h",
            Self::SevenDay => "7d",
        }
    }

    #[inline(always)]
    pub const fn exceeded_error(self) -> OpenAiErrorKind {
        match self {
            Self::FiveHour => OpenAiErrorKind::QuotaExceeded5h,
            Self::SevenDay => OpenAiErrorKind::QuotaExceeded7d,
        }
    }
}

#[inline(always)]
pub const fn bucket_for(now_unix: u64, kind: WindowKind) -> u64 {
    match kind {
        WindowKind::FiveHour => now_unix / WINDOW_5H_SECS,
        WindowKind::SevenDay => now_unix / WINDOW_7D_SECS,
    }
}

/// Tier-3 per-core micro-quota cache line.
/// Owned exclusively by one frontline core on the hot path; mutated off-core
/// only via atomic delta adjustments from the background ledger sync task.
#[repr(C, align(64))]
pub struct CoreWindowSlot {
    micro_rem: AtomicI64,
    local_spent: AtomicI64,
    bucket_id: AtomicU64,
    low_watermark: AtomicI64,
    overdraft_floor: i64,
}

impl CoreWindowSlot {
    fn new(limit: TokenLimit) -> Self {
        let bucket = if limit.is_unlimited() {
            UNLIMITED_BUCKET
        } else {
            UNINITIALIZED_BUCKET
        };
        Self {
            micro_rem: AtomicI64::new(0),
            local_spent: AtomicI64::new(0),
            bucket_id: AtomicU64::new(bucket),
            overdraft_floor: -limit.overdraft_cap(),
            low_watermark: AtomicI64::new(0),
        }
    }

    #[inline(always)]
    pub fn micro_remaining(&self) -> i64 {
        self.micro_rem.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn local_spent(&self) -> i64 {
        self.local_spent.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn bucket(&self) -> u64 {
        self.bucket_id.load(Ordering::Acquire)
    }
}

#[repr(C, align(64))]
pub struct CoreKeySlots {
    pub win_5h: CoreWindowSlot,
    pub win_7d: CoreWindowSlot,
}

impl CoreKeySlots {
    fn from_entry(entry: &AiKeyEntry) -> Self {
        Self {
            win_5h: CoreWindowSlot::new(entry.tokens_5h_limit),
            win_7d: CoreWindowSlot::new(entry.tokens_7d_limit),
        }
    }

    #[inline(always)]
    fn slot(&self, kind: WindowKind) -> &CoreWindowSlot {
        match kind {
            WindowKind::FiveHour => &self.win_5h,
            WindowKind::SevenDay => &self.win_7d,
        }
    }
}

#[repr(C, align(64))]
pub struct CoreQuotaLane {
    slots: Box<[CoreKeySlots]>,
}

/// Tier-2 node-level batch pool for one `(key, window)`.
/// Refilled asynchronously from Tier-1 ETP storage; frontline cores pull
/// micro-slices from `batch_rem` in RAM only when their Tier-3 slot drains.
#[repr(C, align(64))]
pub struct NodeWindowBatch {
    batch_rem: AtomicI64,
    bucket_id: AtomicU64,
    unflushed_delta: AtomicI64,
    micro_slice: AtomicI64,
    limit: TokenLimit,
    overdraft_floor: i64,
    last_expired_bucket: AtomicU64,
    flags: AtomicU8,
}

impl NodeWindowBatch {
    fn new(limit: TokenLimit) -> Self {
        let bucket = if limit.is_unlimited() {
            UNLIMITED_BUCKET
        } else {
            UNINITIALIZED_BUCKET
        };
        Self {
            batch_rem: AtomicI64::new(0),
            bucket_id: AtomicU64::new(bucket),
            unflushed_delta: AtomicI64::new(0),
            micro_slice: AtomicI64::new(1),
            limit,
            overdraft_floor: -limit.overdraft_cap(),
            last_expired_bucket: AtomicU64::new(UNINITIALIZED_BUCKET),
            flags: AtomicU8::new(0),
        }
    }

    #[inline(always)]
    pub fn limit(&self) -> TokenLimit {
        self.limit
    }

    #[inline(always)]
    pub fn overdraft_floor(&self) -> i64 {
        self.overdraft_floor
    }

    #[inline(always)]
    pub fn batch_remaining(&self) -> i64 {
        self.batch_rem.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn micro_slice(&self) -> i64 {
        self.micro_slice.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn bucket(&self) -> u64 {
        self.bucket_id.load(Ordering::Acquire)
    }
}

#[repr(C, align(64))]
pub struct KeyQuotaState {
    pub win_5h: NodeWindowBatch,
    pub win_7d: NodeWindowBatch,
    inflight: AtomicU32,
    max_inflight: u32,
}

impl KeyQuotaState {
    fn from_entry(entry: &AiKeyEntry) -> Self {
        Self {
            win_5h: NodeWindowBatch::new(entry.tokens_5h_limit),
            win_7d: NodeWindowBatch::new(entry.tokens_7d_limit),
            inflight: AtomicU32::new(0),
            max_inflight: entry.max_inflight,
        }
    }

    #[inline(always)]
    fn batch(&self, kind: WindowKind) -> &NodeWindowBatch {
        match kind {
            WindowKind::FiveHour => &self.win_5h,
            WindowKind::SevenDay => &self.win_7d,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct ChargeOutcome {
    pub remaining_5h: i64,
    pub remaining_7d: i64,
    pub overdraft_exceeded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct SyncBatchItem {
    pub bucket_id: u64,
    pub delta: i64,
    pub key_idx: u32,
    pub kind: WindowKind,
    pub set_expire: bool,
}

#[repr(C, align(64))]
struct SyncTrigger {
    notified: AtomicBool,
    notify: Notify,
}

#[repr(C, align(64))]
pub struct AiQuotaLedger {
    keys: Box<[KeyQuotaState]>,
    lanes: Box<[CoreQuotaLane]>,
    etp_healthy: AtomicBool,
    sync: SyncTrigger,
}

const _: () = {
    assert!(std::mem::align_of::<CoreWindowSlot>() == 64);
    assert!(std::mem::size_of::<CoreWindowSlot>() == 64);
    assert!(std::mem::align_of::<CoreKeySlots>() == 64);
    assert!(std::mem::size_of::<CoreKeySlots>() == 128);
    assert!(std::mem::align_of::<CoreQuotaLane>() == 64);
    assert!(std::mem::size_of::<CoreQuotaLane>() == 64);
    assert!(std::mem::align_of::<NodeWindowBatch>() == 64);
    assert!(std::mem::size_of::<NodeWindowBatch>() == 64);
    assert!(std::mem::align_of::<KeyQuotaState>() == 64);
    assert!(std::mem::size_of::<KeyQuotaState>() == 192);
    assert!(std::mem::offset_of!(KeyQuotaState, inflight) == 128);
    assert!(std::mem::align_of::<AiQuotaLedger>() == 64);
    assert!(std::mem::offset_of!(AiQuotaLedger, sync) == 64);
    assert!(std::mem::size_of::<SyncBatchItem>() == 24);
    assert!(std::mem::size_of::<ChargeOutcome>() == 24);
};

impl AiQuotaLedger {
    pub fn from_entries(entries: &[AiKeyEntry], num_lanes: usize) -> Self {
        let lane_count = num_lanes.max(1);
        let keys: Vec<KeyQuotaState> = entries.iter().map(KeyQuotaState::from_entry).collect();
        let mut lanes = Vec::with_capacity(lane_count);
        for _ in 0..lane_count {
            let slots: Vec<CoreKeySlots> = entries.iter().map(CoreKeySlots::from_entry).collect();
            lanes.push(CoreQuotaLane {
                slots: slots.into_boxed_slice(),
            });
        }
        Self {
            keys: keys.into_boxed_slice(),
            lanes: lanes.into_boxed_slice(),
            etp_healthy: AtomicBool::new(false),
            sync: SyncTrigger {
                notified: AtomicBool::new(false),
                notify: Notify::new(),
            },
        }
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[inline(always)]
    pub fn num_lanes(&self) -> usize {
        self.lanes.len()
    }

    #[inline(always)]
    pub fn is_etp_healthy(&self) -> bool {
        self.etp_healthy.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn set_etp_healthy(&self, healthy: bool) {
        self.etp_healthy.store(healthy, Ordering::Release);
    }

    #[inline(always)]
    pub fn state(&self, key_idx: u32) -> Option<&KeyQuotaState> {
        self.keys.get(key_idx as usize)
    }

    #[inline(always)]
    pub fn core_slot(
        &self,
        core_lane: usize,
        key_idx: u32,
        kind: WindowKind,
    ) -> Option<&CoreWindowSlot> {
        let lane = self.lane_for(core_lane);
        lane.slots.get(key_idx as usize).map(|s| s.slot(kind))
    }

    #[inline(always)]
    fn lane_for(&self, core_lane: usize) -> &CoreQuotaLane {
        let idx = if core_lane < self.lanes.len() {
            core_lane
        } else {
            core_lane % self.lanes.len()
        };
        &self.lanes[idx]
    }

    #[inline(always)]
    fn wake_background_sync(&self) {
        if self
            .sync
            .notified
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            self.sync.notify.notify_one();
        }
    }

    pub async fn wait_sync_signal(&self) {
        self.sync.notify.notified().await;
        self.sync.notified.store(false, Ordering::Release);
    }

    #[inline]
    pub fn try_acquire_inflight(&self, key_idx: u32) -> Result<(), OpenAiErrorKind> {
        let Some(k) = self.keys.get(key_idx as usize) else {
            return Err(OpenAiErrorKind::Unauthorized);
        };
        if k.max_inflight == 0 {
            k.inflight.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let mut cur = k.inflight.load(Ordering::Acquire);
        loop {
            if cur >= k.max_inflight {
                return Err(OpenAiErrorKind::TooManyInflight);
            }
            match k.inflight.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline(always)]
    pub fn release_inflight(&self, key_idx: u32) {
        if let Some(k) = self.keys.get(key_idx as usize) {
            k.inflight.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Hot-path quota check. Strictly synchronous, zero ETP I/O.
    /// Fast path touches only the calling core's private 64-byte cache line.
    #[inline]
    pub fn check_quota(
        &self,
        core_lane: usize,
        key_idx: u32,
        now_unix: u64,
    ) -> Result<(), OpenAiErrorKind> {
        let idx = key_idx as usize;
        let Some(core_keys) = self.lane_for(core_lane).slots.get(idx) else {
            return Err(OpenAiErrorKind::Unauthorized);
        };
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        if !fast_core_admit(&core_keys.win_5h, b5) {
            let batch = &self.keys[idx].win_5h;
            self.admit_from_tier2(&core_keys.win_5h, batch, b5, WindowKind::FiveHour)?;
        }
        if !fast_core_admit(&core_keys.win_7d, b7) {
            let batch = &self.keys[idx].win_7d;
            self.admit_from_tier2(&core_keys.win_7d, batch, b7, WindowKind::SevenDay)?;
        }
        Ok(())
    }

    #[cold]
    fn admit_from_tier2(
        &self,
        core_slot: &CoreWindowSlot,
        batch: &NodeWindowBatch,
        current_bucket: u64,
        kind: WindowKind,
    ) -> Result<(), OpenAiErrorKind> {
        if batch.limit.is_unlimited() {
            return Ok(());
        }

        let nb_flags = batch.flags.load(Ordering::Acquire);
        let nb_bucket = batch.bucket_id.load(Ordering::Acquire);
        if nb_bucket != current_bucket || (nb_flags & FLAG_HYDRATED) == 0 {
            if (nb_flags & FLAG_REFILL_REQUESTED) == 0 {
                batch
                    .flags
                    .fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                self.wake_background_sync();
            }
            return Err(OpenAiErrorKind::QuotaStoreUnavailable);
        }

        let want = batch.micro_slice.load(Ordering::Relaxed).max(1);
        loop {
            let cur_core = core_slot.micro_rem.load(Ordering::Acquire);
            if core_slot.bucket_id.load(Ordering::Acquire) == current_bucket && cur_core > 0 {
                return Ok(());
            }

            let granted = pull_micro_slice(batch, want);
            if granted == 0 {
                if (batch.flags.load(Ordering::Relaxed) & FLAG_REFILL_REQUESTED) == 0 {
                    batch
                        .flags
                        .fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                    self.wake_background_sync();
                }
                if !self.etp_healthy.load(Ordering::Acquire) {
                    return Err(OpenAiErrorKind::QuotaStoreUnavailable);
                }
                let flags_now = batch.flags.load(Ordering::Acquire);
                if (flags_now & (FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY)) != 0 {
                    return Err(kind.exceeded_error());
                }
                return Err(OpenAiErrorKind::QuotaStoreUnavailable);
            }

            if batch.batch_rem.load(Ordering::Relaxed) <= want
                && (batch.flags.load(Ordering::Relaxed) & FLAG_REFILL_REQUESTED) == 0
            {
                batch
                    .flags
                    .fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                self.wake_background_sync();
            }

            let prev = core_slot.micro_rem.fetch_add(granted, Ordering::AcqRel);
            if prev.saturating_add(granted) > 0 {
                return Ok(());
            }
        }
    }

    /// Hot-path token charge. Mutates only the calling core's private cache line.
    #[inline]
    pub fn charge_tokens(
        &self,
        core_lane: usize,
        key_idx: u32,
        total_tokens: u64,
        now_unix: u64,
    ) -> ChargeOutcome {
        let idx = key_idx as usize;
        let Some(core_keys) = self.lane_for(core_lane).slots.get(idx) else {
            return ChargeOutcome {
                remaining_5h: 0,
                remaining_7d: 0,
                overdraft_exceeded: false,
            };
        };
        if total_tokens == 0 {
            return ChargeOutcome {
                remaining_5h: core_keys.win_5h.micro_rem.load(Ordering::Acquire),
                remaining_7d: core_keys.win_7d.micro_rem.load(Ordering::Acquire),
                overdraft_exceeded: false,
            };
        }
        let delta = total_tokens.min(MAX_DELTA_STEP) as i64;
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        let (rem5, over5, wake5) = charge_core_window(&core_keys.win_5h, b5, delta);
        let (rem7, over7, wake7) = charge_core_window(&core_keys.win_7d, b7, delta);
        if wake5 {
            self.request_batch_refill(&self.keys[idx].win_5h);
        }
        if wake7 {
            self.request_batch_refill(&self.keys[idx].win_7d);
        }
        ChargeOutcome {
            remaining_5h: rem5,
            remaining_7d: rem7,
            overdraft_exceeded: over5 || over7,
        }
    }

    #[cold]
    fn request_batch_refill(&self, batch: &NodeWindowBatch) {
        if (batch
            .flags
            .fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel)
            & FLAG_REFILL_REQUESTED)
            == 0
        {
            self.wake_background_sync();
        }
    }

    /// Collects all bounded `(key, window)` pairs requiring async ETP ledger sync.
    /// Drains per-core `local_spent` + any prior `unflushed_delta` atomically.
    pub fn collect_sync_batch(&self, now_unix: u64, force_all: bool, out: &mut Vec<SyncBatchItem>) {
        out.clear();
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);
        let healthy = self.etp_healthy.load(Ordering::Acquire);

        for (idx, k) in self.keys.iter().enumerate() {
            for (kind, bucket) in [(WindowKind::FiveHour, b5), (WindowKind::SevenDay, b7)] {
                let batch = k.batch(kind);
                if batch.limit.is_unlimited() {
                    continue;
                }
                let mut drained: i64 = 0;
                for lane in self.lanes.iter() {
                    let d = lane.slots[idx]
                        .slot(kind)
                        .local_spent
                        .swap(0, Ordering::AcqRel);
                    drained = drained.saturating_add(d);
                }
                let carried = batch.unflushed_delta.swap(0, Ordering::AcqRel);
                let delta = drained.saturating_add(carried);

                let flags = batch.flags.load(Ordering::Acquire);
                let cur_bucket = batch.bucket_id.load(Ordering::Acquire);
                let needs_sync = force_all
                    || delta > 0
                    || !healthy
                    || cur_bucket != bucket
                    || (flags & FLAG_HYDRATED) == 0
                    || (flags & FLAG_REFILL_REQUESTED) != 0;

                if needs_sync {
                    batch
                        .flags
                        .fetch_and(!FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                    let set_expire = batch.last_expired_bucket.load(Ordering::Relaxed) != bucket;
                    out.push(SyncBatchItem {
                        key_idx: idx as u32,
                        kind,
                        bucket_id: bucket,
                        delta,
                        set_expire,
                    });
                }
            }
        }
    }

    /// Applies an authoritative Tier-1 ETP ledger result (`etp_total_used`)
    /// into Tier-2 (`NodeWindowBatch`) and re-slices Tier-3 (`CoreWindowSlot`s).
    pub fn apply_sync_result(&self, item: SyncBatchItem, etp_total_used: i64) {
        self.etp_healthy.store(true, Ordering::Release);
        let idx = item.key_idx as usize;
        let Some(k) = self.keys.get(idx) else {
            return;
        };
        let batch = k.batch(item.kind);
        let Some(limit_i64) = batch.limit.limit_i64() else {
            return;
        };
        if item.set_expire {
            batch
                .last_expired_bucket
                .store(item.bucket_id, Ordering::Release);
        }

        let mut inflight_spent: i64 = batch.unflushed_delta.load(Ordering::Acquire).max(0);
        for lane in self.lanes.iter() {
            let s = lane.slots[idx]
                .slot(item.kind)
                .local_spent
                .load(Ordering::Acquire)
                .max(0);
            inflight_spent = inflight_spent.saturating_add(s);
        }
        let true_used = etp_total_used.saturating_add(inflight_spent);
        let global_rem = limit_i64.saturating_sub(true_used);

        if global_rem <= 0 {
            for lane in self.lanes.iter() {
                let cs = lane.slots[idx].slot(item.kind);
                let cur_b = cs.bucket_id.load(Ordering::Acquire);
                if cur_b != item.bucket_id {
                    cs.micro_rem.store(0, Ordering::Release);
                    cs.low_watermark.store(0, Ordering::Release);
                    cs.bucket_id.store(item.bucket_id, Ordering::Release);
                } else {
                    let cur = cs.micro_rem.load(Ordering::Acquire);
                    if cur > 0 {
                        cs.micro_rem.fetch_sub(cur, Ordering::AcqRel);
                    }
                    cs.low_watermark.store(0, Ordering::Release);
                }
            }
            batch.batch_rem.store(0, Ordering::Release);
            batch.micro_slice.store(1, Ordering::Release);
            batch.bucket_id.store(item.bucket_id, Ordering::Release);
            batch.flags.store(
                FLAG_HYDRATED | FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY,
                Ordering::Release,
            );
            return;
        }

        let (node_batch, exhausted_on_empty) = compute_node_batch(limit_i64, global_rem);
        let num_lanes = self.lanes.len() as i64;
        let preseed_each = if node_batch >= num_lanes.saturating_mul(2) {
            (node_batch / num_lanes.saturating_mul(4)).clamp(1, MAX_MICRO_SLICE)
        } else {
            0
        };
        let slice_size = preseed_each.max(1);
        let low_wm = (slice_size / 4).max(0);

        let mut remaining_budget = node_batch;
        for lane in self.lanes.iter() {
            let cs = lane.slots[idx].slot(item.kind);
            cs.low_watermark.store(low_wm, Ordering::Release);
            let cur_b = cs.bucket_id.load(Ordering::Acquire);
            if cur_b != item.bucket_id {
                let grant = preseed_each.min(remaining_budget);
                cs.micro_rem.store(grant, Ordering::Release);
                cs.bucket_id.store(item.bucket_id, Ordering::Release);
                remaining_budget -= grant;
            } else {
                let cur = cs.micro_rem.load(Ordering::Acquire);
                let target = preseed_each.min(remaining_budget);
                let adjust = target.saturating_sub(cur);
                if adjust != 0 {
                    cs.micro_rem.fetch_add(adjust, Ordering::AcqRel);
                }
                remaining_budget -= target;
            }
        }

        batch.batch_rem.store(remaining_budget, Ordering::Release);
        batch.micro_slice.store(slice_size, Ordering::Release);
        batch.bucket_id.store(item.bucket_id, Ordering::Release);
        let flags = FLAG_HYDRATED
            | if exhausted_on_empty {
                FLAG_EXHAUSTED_ON_EMPTY
            } else {
                0
            };
        batch.flags.store(flags, Ordering::Release);
    }

    /// Restores unflushed deltas and zeroes Tier-2 reserve on Tier-1 ETP error.
    /// Existing Tier-3 micro-quotas drain locally; once empty, hot path fails closed.
    pub fn mark_sync_failure(&self, items: &[SyncBatchItem]) {
        self.etp_healthy.store(false, Ordering::Release);
        for item in items {
            let Some(k) = self.keys.get(item.key_idx as usize) else {
                continue;
            };
            let batch = k.batch(item.kind);
            if item.delta > 0 {
                batch
                    .unflushed_delta
                    .fetch_add(item.delta, Ordering::AcqRel);
            }
            batch.batch_rem.store(0, Ordering::Release);
            batch.flags.fetch_and(
                !(FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY),
                Ordering::AcqRel,
            );
        }
    }

    /// Updates ETP health from an idle `PING` probe without touching Tier-1 keys.
    /// When unhealthy, zeroes all Tier-2 reserves so draining cores fail closed.
    pub fn mark_ping_result(&self, healthy: bool) {
        self.etp_healthy.store(healthy, Ordering::Release);
        if healthy {
            return;
        }
        for k in self.keys.iter() {
            for kind in [WindowKind::FiveHour, WindowKind::SevenDay] {
                let batch = k.batch(kind);
                if batch.limit.is_unlimited() {
                    continue;
                }
                batch.batch_rem.store(0, Ordering::Release);
                batch.flags.fetch_and(
                    !(FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY),
                    Ordering::AcqRel,
                );
            }
        }
    }
}

#[inline(always)]
fn fast_core_admit(slot: &CoreWindowSlot, current_bucket: u64) -> bool {
    let b = slot.bucket_id.load(Ordering::Acquire);
    if b == UNLIMITED_BUCKET {
        return true;
    }
    b == current_bucket && slot.micro_rem.load(Ordering::Acquire) > 0
}

#[inline(always)]
fn pull_micro_slice(batch: &NodeWindowBatch, want: i64) -> i64 {
    let mut avail = batch.batch_rem.load(Ordering::Acquire);
    loop {
        if avail <= 0 {
            return 0;
        }
        let take = avail.min(want);
        match batch.batch_rem.compare_exchange_weak(
            avail,
            avail - take,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return take,
            Err(actual) => avail = actual,
        }
    }
}

#[inline(always)]
fn charge_core_window(slot: &CoreWindowSlot, current_bucket: u64, delta: i64) -> (i64, bool, bool) {
    let b = slot.bucket_id.load(Ordering::Relaxed);
    if b == UNLIMITED_BUCKET {
        return (0, false, false);
    }
    slot.local_spent.fetch_add(delta, Ordering::AcqRel);
    if b != current_bucket {
        return (0, false, true);
    }
    let prev = slot.micro_rem.fetch_sub(delta, Ordering::AcqRel);
    let next = prev.saturating_sub(delta);
    let wake = next <= slot.low_watermark.load(Ordering::Relaxed);
    (next, next < slot.overdraft_floor, wake)
}

#[inline(always)]
const fn compute_node_batch(limit_i64: i64, global_rem: i64) -> (i64, bool) {
    if global_rem <= SMALL_FULL_BATCH || global_rem <= limit_i64 / BATCH_DIVISOR {
        return (global_rem, true);
    }
    let quarter = global_rem / BATCH_DIVISOR;
    let batch = if quarter > SMALL_FULL_BATCH {
        quarter
    } else {
        SMALL_FULL_BATCH
    };
    if batch >= global_rem {
        (global_rem, true)
    } else {
        (batch, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AiKeySpec, AiKeyTable, TokenLimit, sha256_token};
    use crate::error::OpenAiErrorKind;

    #[test]
    fn quota_micro_slicing_and_fail_closed() {
        let table = AiKeyTable::build(&[AiKeySpec {
            id: "k1".into(),
            key_hash: sha256_token(b"vda_1"),
            enabled: true,
            expires_at_unix: 0,
            allow_all_models: true,
            allowed_models: vec![],
            tokens_5h_limit: 1_000,
            tokens_7d_limit: 0,
            max_inflight: 1,
        }]);
        let ledger = AiQuotaLedger::from_entries(table.entries(), 4);
        let now = 36_000u64;
        let b5 = bucket_for(now, WindowKind::FiveHour);

        assert_eq!(
            ledger.check_quota(0, 0, now),
            Err(OpenAiErrorKind::QuotaStoreUnavailable)
        );

        let mut batch = Vec::new();
        ledger.collect_sync_batch(now, true, &mut batch);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].delta, 0);

        ledger.apply_sync_result(batch[0], 0);
        let sum_cores: i64 = (0..4)
            .map(|c| {
                ledger
                    .core_slot(c, 0, WindowKind::FiveHour)
                    .unwrap()
                    .micro_remaining()
            })
            .sum();
        assert_eq!(
            sum_cores + ledger.state(0).unwrap().win_5h.batch_remaining(),
            1_000
        );

        assert_eq!(ledger.check_quota(0, 0, now), Ok(()));
        let c = ledger.charge_tokens(0, 0, 990, now);
        assert!(c.overdraft_exceeded);

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].delta, 990);
        ledger.apply_sync_result(batch[0], 990);

        assert_eq!(ledger.check_quota(2, 0, now), Ok(()));
        ledger.charge_tokens(2, 0, 20, now);
        assert_eq!(
            ledger.check_quota(2, 0, now),
            Err(OpenAiErrorKind::QuotaExceeded5h)
        );

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(batch[0].delta, 20);
        ledger.mark_sync_failure(&batch);
        assert_eq!(
            ledger.check_quota(2, 0, now),
            Err(OpenAiErrorKind::QuotaStoreUnavailable)
        );

        ledger.collect_sync_batch(now, false, &mut batch);
        assert_eq!(
            batch[0],
            SyncBatchItem {
                key_idx: 0,
                kind: WindowKind::FiveHour,
                bucket_id: b5,
                delta: 20,
                set_expire: false,
            }
        );
        assert_eq!(TokenLimit::from_raw(1_000).overdraft_cap(), 50);
    }
}
