use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

const MAX_DRAIN_LANES: usize = 256;

#[repr(C, align(64))]
struct DrainLane {
    active: AtomicUsize,
}

impl DrainLane {
    const fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
        }
    }
}

static DRAIN_LANES: [DrainLane; MAX_DRAIN_LANES] = [const { DrainLane::new() }; MAX_DRAIN_LANES];
static DRAINING: AtomicBool = AtomicBool::new(false);
static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(1);
static DRAINING_WORKERS: AtomicUsize = AtomicUsize::new(0);
static DRAIN_DONE: Notify = Notify::const_new();

#[inline(always)]
fn lane_slot(lane: usize) -> &'static DrainLane {
    &DRAIN_LANES[lane & (MAX_DRAIN_LANES - 1)]
}

#[inline]
fn total_active_inflight() -> usize {
    let n = ACTIVE_WORKERS
        .load(Ordering::Acquire)
        .clamp(1, MAX_DRAIN_LANES);
    let mut sum = 0usize;
    for slot in &DRAIN_LANES[..n] {
        sum += slot.active.load(Ordering::Acquire);
    }
    sum
}

pub(crate) struct InflightGuard {
    lane: usize,
}

impl Drop for InflightGuard {
    #[inline(always)]
    fn drop(&mut self) {
        let prev = lane_slot(self.lane).active.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 && DRAINING.load(Ordering::Acquire) && total_active_inflight() == 0 {
            DRAIN_DONE.notify_waiters();
        }
    }
}

#[inline(always)]
pub(crate) fn enter_inflight_request() -> InflightGuard {
    let lane = velda_core::worker::current_core_lane();
    lane_slot(lane).active.fetch_add(1, Ordering::Relaxed);
    InflightGuard { lane }
}

#[inline(always)]
pub(crate) fn is_worker_draining() -> bool {
    DRAINING.load(Ordering::Relaxed)
}

pub(crate) fn init_worker_drain(worker_count: usize) {
    ACTIVE_WORKERS.store(worker_count.clamp(1, MAX_DRAIN_LANES), Ordering::Release);
    DRAINING_WORKERS.store(0, Ordering::Release);
    DRAINING.store(false, Ordering::Release);
}

pub(crate) async fn drain_worker_inflight(grace: Duration) -> usize {
    DRAINING.store(true, Ordering::Release);
    let workers = ACTIVE_WORKERS.load(Ordering::Acquire);
    let arrived = DRAINING_WORKERS.fetch_add(1, Ordering::AcqRel) + 1;
    if arrived >= workers && total_active_inflight() == 0 {
        DRAIN_DONE.notify_waiters();
        return 0;
    }

    let deadline = tokio::time::Instant::now() + grace;
    loop {
        let notified = DRAIN_DONE.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if DRAINING_WORKERS.load(Ordering::Acquire) >= workers && total_active_inflight() == 0 {
            return 0;
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return total_active_inflight();
        }
    }
}
