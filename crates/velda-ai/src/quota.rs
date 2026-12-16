use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, Ordering};

use tokio::sync::Notify;

use crate::auth::{AiKeyEntry, TokenLimit};
use crate::error::OpenAiErrorKind;
use crate::{WINDOW_5H_SECS, WINDOW_7D_SECS};

const UNINITIALIZED_BUCKET: u32 = u32::MAX;
const UNLIMITED_BUCKET: u32 = u32::MAX - 1;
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

    #[inline(always)]
    const fn index(self) -> usize {
        match self {
            Self::FiveHour => 0,
            Self::SevenDay => 1,
        }
    }
}

#[inline(always)]
pub const fn bucket_for(now_unix: u64, kind: WindowKind) -> u32 {
    let b = match kind {
        WindowKind::FiveHour => now_unix / WINDOW_5H_SECS,
        WindowKind::SevenDay => now_unix / WINDOW_7D_SECS,
    };
    b as u32
}

#[repr(C, align(32))]
pub struct CoreKeySlot {
    rem_5h: AtomicI64,
    spent_5h: AtomicU32,
    bucket_5h: AtomicU32,
    rem_7d: AtomicI64,
    spent_7d: AtomicU32,
    bucket_7d: AtomicU32,
}

impl CoreKeySlot {
    fn from_limits(limit_5h: TokenLimit, limit_7d: TokenLimit) -> Self {
        let b5 = if limit_5h.is_unlimited() {
            UNLIMITED_BUCKET
        } else {
            UNINITIALIZED_BUCKET
        };
        let b7 = if limit_7d.is_unlimited() {
            UNLIMITED_BUCKET
        } else {
            UNINITIALIZED_BUCKET
        };
        Self {
            rem_5h: AtomicI64::new(0),
            spent_5h: AtomicU32::new(0),
            bucket_5h: AtomicU32::new(b5),
            rem_7d: AtomicI64::new(0),
            spent_7d: AtomicU32::new(0),
            bucket_7d: AtomicU32::new(b7),
        }
    }

    #[inline(always)]
    pub fn micro_remaining(&self, kind: WindowKind) -> i64 {
        match kind {
            WindowKind::FiveHour => self.rem_5h.load(Ordering::Acquire),
            WindowKind::SevenDay => self.rem_7d.load(Ordering::Acquire),
        }
    }

    #[inline(always)]
    pub fn local_spent(&self, kind: WindowKind) -> u32 {
        match kind {
            WindowKind::FiveHour => self.spent_5h.load(Ordering::Acquire),
            WindowKind::SevenDay => self.spent_7d.load(Ordering::Acquire),
        }
    }

    #[inline(always)]
    pub fn bucket(&self, kind: WindowKind) -> u32 {
        match kind {
            WindowKind::FiveHour => self.bucket_5h.load(Ordering::Acquire),
            WindowKind::SevenDay => self.bucket_7d.load(Ordering::Acquire),
        }
    }

    #[inline(always)]
    fn window_fields(&self, kind: WindowKind) -> (&AtomicI64, &AtomicU32, &AtomicU32) {
        match kind {
            WindowKind::FiveHour => (&self.rem_5h, &self.spent_5h, &self.bucket_5h),
            WindowKind::SevenDay => (&self.rem_7d, &self.spent_7d, &self.bucket_7d),
        }
    }
}

#[repr(C, align(64))]
pub struct CoreQuotaLane {
    slots: Box<[CoreKeySlot]>,
}

#[repr(C)]
pub struct NodeWindowBatch {
    batch_rem: AtomicI64,
    unflushed_delta: AtomicI64,
    limit: TokenLimit,
    bucket_id: AtomicU32,
    micro_slice: AtomicU32,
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
            unflushed_delta: AtomicI64::new(0),
            limit,
            bucket_id: AtomicU32::new(bucket),
            micro_slice: AtomicU32::new(1),
        }
    }

    #[inline(always)]
    pub fn limit(&self) -> TokenLimit {
        self.limit
    }

    #[inline(always)]
    pub fn batch_remaining(&self) -> i64 {
        self.batch_rem.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn micro_slice(&self) -> u32 {
        self.micro_slice.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn bucket(&self) -> u32 {
        self.bucket_id.load(Ordering::Acquire)
    }
}

#[repr(C, align(64))]
pub struct KeyQuotaState {
    pub win_5h: NodeWindowBatch,
    pub win_7d: NodeWindowBatch,
    inflight: AtomicU32,
    max_inflight: u32,
    flags_5h: AtomicU8,
    flags_7d: AtomicU8,
    _pad: [u8; 54],
}

impl KeyQuotaState {
    fn from_limits(limit_5h: TokenLimit, limit_7d: TokenLimit, max_inflight: u32) -> Self {
        Self {
            win_5h: NodeWindowBatch::new(limit_5h),
            win_7d: NodeWindowBatch::new(limit_7d),
            inflight: AtomicU32::new(0),
            max_inflight,
            flags_5h: AtomicU8::new(0),
            flags_7d: AtomicU8::new(0),
            _pad: [0u8; 54],
        }
    }

    #[inline(always)]
    fn batch(&self, kind: WindowKind) -> &NodeWindowBatch {
        match kind {
            WindowKind::FiveHour => &self.win_5h,
            WindowKind::SevenDay => &self.win_7d,
        }
    }

    #[inline(always)]
    fn flags(&self, kind: WindowKind) -> &AtomicU8 {
        match kind {
            WindowKind::FiveHour => &self.flags_5h,
            WindowKind::SevenDay => &self.flags_7d,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct ChargeOutcome {
    pub remaining_5h: i64,
    pub remaining_7d: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct SyncBatchItem {
    pub delta: i64,
    pub bucket_id: u64,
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
    last_expired: Box<[[AtomicU32; 2]]>,
    etp_healthy: AtomicBool,
    sync: SyncTrigger,
}

const _: () = {
    assert!(std::mem::align_of::<CoreKeySlot>() == 32);
    assert!(std::mem::size_of::<CoreKeySlot>() == 32);
    assert!(std::mem::align_of::<CoreQuotaLane>() == 64);
    assert!(std::mem::size_of::<CoreQuotaLane>() == 64);
    assert!(std::mem::size_of::<NodeWindowBatch>() == 32);
    assert!(std::mem::align_of::<KeyQuotaState>() == 64);
    assert!(std::mem::size_of::<KeyQuotaState>() == 128);
    assert!(std::mem::offset_of!(KeyQuotaState, inflight) == 64);
    assert!(std::mem::align_of::<AiQuotaLedger>() == 64);
    assert!(std::mem::offset_of!(AiQuotaLedger, sync) == 64);
    assert!(std::mem::size_of::<SyncBatchItem>() == 24);
    assert!(std::mem::size_of::<ChargeOutcome>() == 16);
};

impl AiQuotaLedger {
    pub fn from_entries(entries: &[AiKeyEntry], num_lanes: usize) -> Self {
        let limits: Vec<(u64, u64, u32)> = entries
            .iter()
            .map(|e| (e.tokens_5h_limit, e.tokens_7d_limit, e.max_inflight))
            .collect();
        Self::from_limits(&limits, num_lanes)
    }

    pub fn from_limits(limits: &[(u64, u64, u32)], num_lanes: usize) -> Self {
        let lane_count = num_lanes.max(1);
        let keys: Vec<KeyQuotaState> = limits
            .iter()
            .map(|&(l5, l7, max_in)| {
                KeyQuotaState::from_limits(
                    TokenLimit::from_raw(l5),
                    TokenLimit::from_raw(l7),
                    max_in,
                )
            })
            .collect();
        let mut lanes = Vec::with_capacity(lane_count);
        for _ in 0..lane_count {
            let slots: Vec<CoreKeySlot> = limits
                .iter()
                .map(|&(l5, l7, _)| {
                    CoreKeySlot::from_limits(TokenLimit::from_raw(l5), TokenLimit::from_raw(l7))
                })
                .collect();
            lanes.push(CoreQuotaLane {
                slots: slots.into_boxed_slice(),
            });
        }
        let last_expired: Vec<[AtomicU32; 2]> = (0..limits.len())
            .map(|_| {
                [
                    AtomicU32::new(UNINITIALIZED_BUCKET),
                    AtomicU32::new(UNINITIALIZED_BUCKET),
                ]
            })
            .collect();
        Self {
            keys: keys.into_boxed_slice(),
            lanes: lanes.into_boxed_slice(),
            last_expired: last_expired.into_boxed_slice(),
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
    pub fn core_slot(&self, core_lane: usize, key_idx: u32) -> Option<&CoreKeySlot> {
        self.lane_for(core_lane).slots.get(key_idx as usize)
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

    #[inline]
    pub fn check_quota(
        &self,
        core_lane: usize,
        key_idx: u32,
        now_unix: u64,
    ) -> Result<(), OpenAiErrorKind> {
        let idx = key_idx as usize;
        let Some(core_slot) = self.lane_for(core_lane).slots.get(idx) else {
            return Err(OpenAiErrorKind::Unauthorized);
        };
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        if !fast_core_admit(&core_slot.rem_5h, &core_slot.bucket_5h, b5) {
            let k = &self.keys[idx];
            self.admit_from_tier2(
                &core_slot.rem_5h,
                &core_slot.bucket_5h,
                &k.win_5h,
                &k.flags_5h,
                b5,
                WindowKind::FiveHour,
            )?;
        }
        if !fast_core_admit(&core_slot.rem_7d, &core_slot.bucket_7d, b7) {
            let k = &self.keys[idx];
            self.admit_from_tier2(
                &core_slot.rem_7d,
                &core_slot.bucket_7d,
                &k.win_7d,
                &k.flags_7d,
                b7,
                WindowKind::SevenDay,
            )?;
        }
        Ok(())
    }

    #[cold]
    fn admit_from_tier2(
        &self,
        core_rem: &AtomicI64,
        core_bucket: &AtomicU32,
        batch: &NodeWindowBatch,
        flags: &AtomicU8,
        current_bucket: u32,
        kind: WindowKind,
    ) -> Result<(), OpenAiErrorKind> {
        if batch.limit.is_unlimited() {
            return Ok(());
        }

        let nb_flags = flags.load(Ordering::Acquire);
        let nb_bucket = batch.bucket_id.load(Ordering::Acquire);
        if nb_bucket != current_bucket || (nb_flags & FLAG_HYDRATED) == 0 {
            if (nb_flags & FLAG_REFILL_REQUESTED) == 0 {
                flags.fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                self.wake_background_sync();
            }
            return Err(OpenAiErrorKind::QuotaStoreUnavailable);
        }

        let want = (batch.micro_slice.load(Ordering::Relaxed) as i64).max(1);
        loop {
            let cur_core = core_rem.load(Ordering::Acquire);
            if core_bucket.load(Ordering::Acquire) == current_bucket && cur_core > 0 {
                return Ok(());
            }

            let granted = pull_micro_slice(batch, want);
            if granted == 0 {
                if (flags.load(Ordering::Relaxed) & FLAG_REFILL_REQUESTED) == 0 {
                    flags.fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                    self.wake_background_sync();
                }
                if !self.etp_healthy.load(Ordering::Acquire) {
                    return Err(OpenAiErrorKind::QuotaStoreUnavailable);
                }
                let flags_now = flags.load(Ordering::Acquire);
                if (flags_now & (FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY)) != 0 {
                    return Err(kind.exceeded_error());
                }
                return Err(OpenAiErrorKind::QuotaStoreUnavailable);
            }

            if batch.batch_rem.load(Ordering::Relaxed) <= want
                && (flags.load(Ordering::Relaxed) & FLAG_REFILL_REQUESTED) == 0
            {
                flags.fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                self.wake_background_sync();
            }

            let prev = core_rem.fetch_add(granted, Ordering::AcqRel);
            core_bucket.store(current_bucket, Ordering::Release);
            if prev.saturating_add(granted) > 0 {
                return Ok(());
            }
        }
    }

    #[inline]
    pub fn charge_tokens(
        &self,
        core_lane: usize,
        key_idx: u32,
        total_tokens: u64,
        now_unix: u64,
    ) -> ChargeOutcome {
        let idx = key_idx as usize;
        let Some(core_slot) = self.lane_for(core_lane).slots.get(idx) else {
            return ChargeOutcome {
                remaining_5h: 0,
                remaining_7d: 0,
            };
        };
        if total_tokens == 0 {
            return ChargeOutcome {
                remaining_5h: core_slot.rem_5h.load(Ordering::Acquire),
                remaining_7d: core_slot.rem_7d.load(Ordering::Acquire),
            };
        }
        let delta = total_tokens.min(MAX_DELTA_STEP) as i64;
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        let (rem5, wake5) = charge_core_window(
            &core_slot.rem_5h,
            &core_slot.spent_5h,
            &core_slot.bucket_5h,
            b5,
            delta,
        );
        let (rem7, wake7) = charge_core_window(
            &core_slot.rem_7d,
            &core_slot.spent_7d,
            &core_slot.bucket_7d,
            b7,
            delta,
        );
        if wake5 {
            self.request_batch_refill(&self.keys[idx].flags_5h);
        }
        if wake7 {
            self.request_batch_refill(&self.keys[idx].flags_7d);
        }
        ChargeOutcome {
            remaining_5h: rem5,
            remaining_7d: rem7,
        }
    }

    #[cold]
    fn request_batch_refill(&self, flags: &AtomicU8) {
        if (flags.fetch_or(FLAG_REFILL_REQUESTED, Ordering::AcqRel) & FLAG_REFILL_REQUESTED) == 0 {
            self.wake_background_sync();
        }
    }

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
                    let (_, spent, _) = lane.slots[idx].window_fields(kind);
                    let d = spent.swap(0, Ordering::AcqRel) as i64;
                    drained = drained.saturating_add(d);
                }
                let carried = batch.unflushed_delta.swap(0, Ordering::AcqRel);
                let delta = drained.saturating_add(carried);

                let flags_atom = k.flags(kind);
                let flags = flags_atom.load(Ordering::Acquire);
                let cur_bucket = batch.bucket_id.load(Ordering::Acquire);
                let needs_sync = force_all
                    || delta > 0
                    || !healthy
                    || cur_bucket != bucket
                    || (flags & FLAG_HYDRATED) == 0
                    || (flags & FLAG_REFILL_REQUESTED) != 0;

                if needs_sync {
                    flags_atom.fetch_and(!FLAG_REFILL_REQUESTED, Ordering::AcqRel);
                    let set_expire =
                        self.last_expired[idx][kind.index()].load(Ordering::Relaxed) != bucket;
                    out.push(SyncBatchItem {
                        key_idx: idx as u32,
                        kind,
                        bucket_id: bucket as u64,
                        delta,
                        set_expire,
                    });
                }
            }
        }
    }

    pub fn apply_sync_result(&self, item: SyncBatchItem, etp_total_used: i64) {
        self.etp_healthy.store(true, Ordering::Release);
        let idx = item.key_idx as usize;
        let Some(k) = self.keys.get(idx) else {
            return;
        };
        let batch = k.batch(item.kind);
        let flags_atom = k.flags(item.kind);
        let Some(limit_i64) = batch.limit.limit_i64() else {
            return;
        };
        let bucket_u32 = item.bucket_id as u32;
        if item.set_expire {
            self.last_expired[idx][item.kind.index()].store(bucket_u32, Ordering::Release);
        }

        let mut inflight_spent: i64 = batch.unflushed_delta.load(Ordering::Acquire).max(0);
        for lane in self.lanes.iter() {
            let (_, spent, _) = lane.slots[idx].window_fields(item.kind);
            let s = spent.load(Ordering::Acquire) as i64;
            inflight_spent = inflight_spent.saturating_add(s);
        }
        let true_used = etp_total_used.saturating_add(inflight_spent);
        let global_rem = limit_i64.saturating_sub(true_used);

        if global_rem <= 0 {
            for lane in self.lanes.iter() {
                let (rem, _, b_atom) = lane.slots[idx].window_fields(item.kind);
                let cur_b = b_atom.load(Ordering::Acquire);
                if cur_b != bucket_u32 {
                    rem.store(0, Ordering::Release);
                    b_atom.store(bucket_u32, Ordering::Release);
                } else {
                    let cur = rem.load(Ordering::Acquire);
                    if cur > 0 {
                        rem.fetch_sub(cur, Ordering::AcqRel);
                    }
                }
            }
            batch.batch_rem.store(0, Ordering::Release);
            batch.micro_slice.store(1, Ordering::Release);
            batch.bucket_id.store(bucket_u32, Ordering::Release);
            flags_atom.store(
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
        let slice_size = preseed_each.max(1) as u32;

        let mut remaining_budget = node_batch;
        for lane in self.lanes.iter() {
            let (rem, _, b_atom) = lane.slots[idx].window_fields(item.kind);
            let cur_b = b_atom.load(Ordering::Acquire);
            if cur_b != bucket_u32 {
                let grant = preseed_each.min(remaining_budget);
                rem.store(grant, Ordering::Release);
                b_atom.store(bucket_u32, Ordering::Release);
                remaining_budget -= grant;
            } else {
                let cur = rem.load(Ordering::Acquire);
                let target = preseed_each.min(remaining_budget);
                let adjust = target.saturating_sub(cur);
                if adjust != 0 {
                    rem.fetch_add(adjust, Ordering::AcqRel);
                }
                remaining_budget -= target;
            }
        }

        batch.batch_rem.store(remaining_budget, Ordering::Release);
        batch.micro_slice.store(slice_size, Ordering::Release);
        batch.bucket_id.store(bucket_u32, Ordering::Release);
        let flags = FLAG_HYDRATED
            | if exhausted_on_empty {
                FLAG_EXHAUSTED_ON_EMPTY
            } else {
                0
            };
        flags_atom.store(flags, Ordering::Release);
    }

    pub fn mark_sync_failure(&self, items: &[SyncBatchItem]) {
        self.etp_healthy.store(false, Ordering::Release);
        for item in items {
            let Some(k) = self.keys.get(item.key_idx as usize) else {
                continue;
            };
            let batch = k.batch(item.kind);
            let flags = k.flags(item.kind);
            if item.delta > 0 {
                batch
                    .unflushed_delta
                    .fetch_add(item.delta, Ordering::AcqRel);
            }
            batch.batch_rem.store(0, Ordering::Release);
            flags.fetch_and(
                !(FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY),
                Ordering::AcqRel,
            );
        }
    }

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
                k.flags(kind).fetch_and(
                    !(FLAG_GLOBAL_EXHAUSTED | FLAG_EXHAUSTED_ON_EMPTY),
                    Ordering::AcqRel,
                );
            }
        }
    }
}

#[inline(always)]
fn fast_core_admit(rem: &AtomicI64, bucket: &AtomicU32, current_bucket: u32) -> bool {
    let b = bucket.load(Ordering::Acquire);
    if b == UNLIMITED_BUCKET {
        return true;
    }
    b == current_bucket && rem.load(Ordering::Acquire) > 0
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
fn charge_core_window(
    rem: &AtomicI64,
    spent: &AtomicU32,
    bucket: &AtomicU32,
    current_bucket: u32,
    delta: i64,
) -> (i64, bool) {
    let b = bucket.load(Ordering::Relaxed);
    if b == UNLIMITED_BUCKET {
        return (0, false);
    }
    let add_u32 = delta.clamp(0, u32::MAX as i64) as u32;
    let _ = spent.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
        Some(cur.saturating_add(add_u32))
    });
    if b != current_bucket {
        return (0, true);
    }
    let prev = rem.fetch_sub(delta, Ordering::AcqRel);
    let next = prev.saturating_sub(delta);
    let wake = next <= (prev >> 2) || next <= 0;
    (next, wake)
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
        let tok = b"vda_000000000000000000000000000000000000000000000001";
        let table = AiKeyTable::build(
            &[AiKeySpec {
                key_hash: sha256_token(tok),
                expires_at_unix: 0,
                allowed_models: vec!["*".into()],
                tokens_5h_limit: 1_000,
                tokens_7d_limit: 0,
                max_inflight: 1,
            }],
            &[],
        );
        let ledger = AiQuotaLedger::from_entries(table.entries(), 4);
        let now = 36_000u64;
        let b5 = bucket_for(now, WindowKind::FiveHour) as u64;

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
                    .core_slot(c, 0)
                    .unwrap()
                    .micro_remaining(WindowKind::FiveHour)
            })
            .sum();
        assert_eq!(
            sum_cores + ledger.state(0).unwrap().win_5h.batch_remaining(),
            1_000
        );

        assert_eq!(ledger.check_quota(0, 0, now), Ok(()));
        let c = ledger.charge_tokens(0, 0, 990, now);
        assert!(c.remaining_5h < 0);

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
