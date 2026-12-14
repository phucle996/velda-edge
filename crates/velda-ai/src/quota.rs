use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

use crate::auth::{AiKeyEntry, TokenLimit};
use crate::error::OpenAiErrorKind;
use crate::{WINDOW_5H_SECS, WINDOW_7D_SECS};

const UNINITIALIZED_BUCKET: u64 = u64::MAX;
const MAX_DELTA_STEP: u64 = (i64::MAX / 4) as u64;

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

#[repr(C, align(64))]
pub struct WindowSlot {
    remaining: AtomicI64,
    pending_delta: AtomicI64,
    window_bucket: AtomicU64,
    limit: TokenLimit,
    overdraft_floor: i64,
}

impl WindowSlot {
    pub fn new(limit: TokenLimit) -> Self {
        Self {
            remaining: AtomicI64::new(0),
            pending_delta: AtomicI64::new(0),
            window_bucket: AtomicU64::new(UNINITIALIZED_BUCKET),
            limit,
            overdraft_floor: -limit.overdraft_cap(),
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
    pub fn remaining(&self) -> i64 {
        self.remaining.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn pending_delta(&self) -> i64 {
        self.pending_delta.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn bucket(&self) -> u64 {
        self.window_bucket.load(Ordering::Acquire)
    }
}

#[repr(C, align(64))]
pub struct KeyQuotaState {
    pub win_5h: WindowSlot,
    pub win_7d: WindowSlot,
    inflight: AtomicU32,
    max_inflight: u32,
}

impl KeyQuotaState {
    fn from_entry(entry: &AiKeyEntry) -> Self {
        Self {
            win_5h: WindowSlot::new(entry.tokens_5h_limit),
            win_7d: WindowSlot::new(entry.tokens_7d_limit),
            inflight: AtomicU32::new(0),
            max_inflight: entry.max_inflight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmitOutcome {
    Admitted,
    NeedsSync { sync_5h: bool, sync_7d: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChargeOutcome {
    pub remaining_5h: i64,
    pub remaining_7d: i64,
    pub overdraft_exceeded: bool,
}

pub struct AiQuotaLedger {
    keys: Box<[KeyQuotaState]>,
    etp_healthy: AtomicBool,
}

impl AiQuotaLedger {
    pub fn from_entries(entries: &[AiKeyEntry]) -> Self {
        let keys: Vec<KeyQuotaState> = entries.iter().map(KeyQuotaState::from_entry).collect();
        Self {
            keys: keys.into_boxed_slice(),
            etp_healthy: AtomicBool::new(true),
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

    pub fn check_quota(
        &self,
        key_idx: u32,
        now_unix: u64,
    ) -> Result<AdmitOutcome, OpenAiErrorKind> {
        let Some(k) = self.keys.get(key_idx as usize) else {
            return Err(OpenAiErrorKind::Unauthorized);
        };
        let healthy = self.etp_healthy.load(Ordering::Acquire);
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        let sync_5h = check_window(&k.win_5h, b5, WindowKind::FiveHour, healthy)?;
        let sync_7d = check_window(&k.win_7d, b7, WindowKind::SevenDay, healthy)?;

        if sync_5h || sync_7d {
            Ok(AdmitOutcome::NeedsSync { sync_5h, sync_7d })
        } else {
            Ok(AdmitOutcome::Admitted)
        }
    }

    pub fn charge_tokens(&self, key_idx: u32, total_tokens: u64, now_unix: u64) -> ChargeOutcome {
        let Some(k) = self.keys.get(key_idx as usize) else {
            return ChargeOutcome {
                remaining_5h: 0,
                remaining_7d: 0,
                overdraft_exceeded: false,
            };
        };
        if total_tokens == 0 {
            return ChargeOutcome {
                remaining_5h: k.win_5h.remaining.load(Ordering::Acquire),
                remaining_7d: k.win_7d.remaining.load(Ordering::Acquire),
                overdraft_exceeded: false,
            };
        }
        let delta = total_tokens.min(MAX_DELTA_STEP) as i64;
        let b5 = bucket_for(now_unix, WindowKind::FiveHour);
        let b7 = bucket_for(now_unix, WindowKind::SevenDay);

        let (rem5, over5) = charge_window(&k.win_5h, b5, delta);
        let (rem7, over7) = charge_window(&k.win_7d, b7, delta);
        ChargeOutcome {
            remaining_5h: rem5,
            remaining_7d: rem7,
            overdraft_exceeded: over5 || over7,
        }
    }

    pub fn take_pending_delta(&self, key_idx: u32, kind: WindowKind) -> i64 {
        let Some(k) = self.keys.get(key_idx as usize) else {
            return 0;
        };
        let slot = match kind {
            WindowKind::FiveHour => &k.win_5h,
            WindowKind::SevenDay => &k.win_7d,
        };
        if slot.limit.is_unlimited() {
            return 0;
        }
        slot.pending_delta.swap(0, Ordering::AcqRel)
    }

    pub fn restore_pending_delta(&self, key_idx: u32, kind: WindowKind, delta: i64) {
        if delta <= 0 {
            return;
        }
        if let Some(k) = self.keys.get(key_idx as usize) {
            let slot = match kind {
                WindowKind::FiveHour => &k.win_5h,
                WindowKind::SevenDay => &k.win_7d,
            };
            slot.pending_delta.fetch_add(delta, Ordering::AcqRel);
        }
    }

    pub fn apply_etp_sync(
        &self,
        key_idx: u32,
        kind: WindowKind,
        bucket_id: u64,
        etp_total_used: i64,
    ) {
        self.etp_healthy.store(true, Ordering::Release);
        let Some(k) = self.keys.get(key_idx as usize) else {
            return;
        };
        let slot = match kind {
            WindowKind::FiveHour => &k.win_5h,
            WindowKind::SevenDay => &k.win_7d,
        };
        let Some(limit_i64) = slot.limit.limit_i64() else {
            return;
        };
        let in_flight_pending = slot.pending_delta.load(Ordering::Acquire).max(0);
        let true_used = etp_total_used.saturating_add(in_flight_pending);
        let new_rem = limit_i64
            .saturating_sub(true_used)
            .max(slot.overdraft_floor);
        slot.remaining.store(new_rem, Ordering::Release);
        slot.window_bucket.store(bucket_id, Ordering::Release);
    }

    pub fn mark_etp_failure(&self, key_idx: u32, kind: WindowKind, failed_delta: i64) {
        self.etp_healthy.store(false, Ordering::Release);
        self.restore_pending_delta(key_idx, kind, failed_delta);
    }
}

#[inline(always)]
fn check_window(
    slot: &WindowSlot,
    current_bucket: u64,
    kind: WindowKind,
    etp_healthy: bool,
) -> Result<bool, OpenAiErrorKind> {
    if slot.limit.is_unlimited() {
        return Ok(false);
    }
    let b = slot.window_bucket.load(Ordering::Acquire);
    if b != current_bucket {
        return Ok(true);
    }
    let rem = slot.remaining.load(Ordering::Acquire);
    if rem > 0 {
        return Ok(false);
    }
    if !etp_healthy {
        return Err(OpenAiErrorKind::QuotaStoreUnavailable);
    }
    Err(kind.exceeded_error())
}

#[inline(always)]
fn charge_window(slot: &WindowSlot, current_bucket: u64, delta: i64) -> (i64, bool) {
    if slot.limit.is_unlimited() {
        return (0, false);
    }
    slot.pending_delta.fetch_add(delta, Ordering::AcqRel);
    let b = slot.window_bucket.load(Ordering::Acquire);
    if b != current_bucket {
        return (0, false);
    }
    let floor = slot.overdraft_floor;
    let mut cur = slot.remaining.load(Ordering::Acquire);
    loop {
        let raw_next = cur.saturating_sub(delta);
        let clamped = if raw_next < floor { floor } else { raw_next };
        match slot.remaining.compare_exchange_weak(
            cur,
            clamped,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return (clamped, raw_next < floor),
            Err(actual) => cur = actual,
        }
    }
}
