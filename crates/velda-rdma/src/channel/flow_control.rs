use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

use crate::error::RdmaError;

pub struct CreditFlowControl {
    remote_send_credits: AtomicU32,
    unreplenished_recvs: AtomicU32,
    pub replenish_threshold: u32,
    notify: Notify,
}

impl CreditFlowControl {
    pub fn new(initial_credits: u32) -> Self {
        let threshold = (initial_credits / 8)
            .clamp(8, 32)
            .min((initial_credits / 2).max(1));
        Self {
            remote_send_credits: AtomicU32::new(initial_credits),
            unreplenished_recvs: AtomicU32::new(0),
            replenish_threshold: threshold,
            notify: Notify::new(),
        }
    }

    pub async fn acquire_send_credit(&self, timeout: Duration) -> Result<(), RdmaError> {
        if self.try_acquire_send_credit().is_ok() {
            return Ok(());
        }

        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            if self.try_acquire_send_credit().is_ok() {
                return Ok(());
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(RdmaError::InsufficientCredits {
                    available: 0,
                    required: 1,
                });
            }

            if tokio::time::timeout(deadline - now, notified)
                .await
                .is_err()
            {
                return Err(RdmaError::Timeout(
                    "Timed out waiting for remote RDMA send credits".into(),
                ));
            }
            if self.try_acquire_send_credit().is_ok() {
                return Ok(());
            }
        }
    }

    #[inline(always)]
    pub fn try_acquire_send_credit(&self) -> Result<(), RdmaError> {
        let mut current = self.remote_send_credits.load(Ordering::Acquire);
        loop {
            if current == 0 {
                return Err(RdmaError::InsufficientCredits {
                    available: 0,
                    required: 1,
                });
            }
            match self.remote_send_credits.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    #[inline(always)]
    pub fn add_remote_credits(&self, credits: u32, max_credits: u32) {
        if credits == 0 {
            return;
        }
        let mut current = self.remote_send_credits.load(Ordering::Acquire);
        loop {
            let next = current.saturating_add(credits).min(max_credits);
            match self.remote_send_credits.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.notify.notify_waiters();
                    break;
                }
                Err(actual) => current = actual,
            }
        }
    }

    #[inline(always)]
    pub fn on_recv_consumed(&self) -> bool {
        let count = self.unreplenished_recvs.fetch_add(1, Ordering::AcqRel) + 1;
        count >= self.replenish_threshold
    }

    #[inline(always)]
    pub fn take_pending_replenishment(&self) -> u32 {
        self.unreplenished_recvs.swap(0, Ordering::AcqRel)
    }

    #[inline(always)]
    pub fn add_pending_credits(&self, credits: u32) {
        self.unreplenished_recvs
            .fetch_add(credits, Ordering::Release);
    }

    #[inline(always)]
    pub fn available_send_credits(&self) -> u32 {
        self.remote_send_credits.load(Ordering::Relaxed)
    }
}
