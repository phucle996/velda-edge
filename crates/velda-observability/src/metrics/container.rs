use std::sync::atomic::{AtomicU64, Ordering};

pub const CONTAINER_ACTION_BUCKETS: usize = 3;
pub const CONTAINER_TRAP_BUCKETS: usize = 13;
pub const CONTAINER_DUR_BUCKETS: usize = 8;

pub const CONTAINER_ACTION_CONTINUE: u8 = 0;
pub const CONTAINER_ACTION_RESPOND: u8 = 1;
pub const CONTAINER_ACTION_REJECT: u8 = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerCompletion {
    pub duration_ns: u64,
    pub fuel_used: u64,
    pub host_calls: u32,
    pub dirty_pages: u32,
    pub log_bytes: u32,
    pub log_truncated: bool,
    pub action_code: u8,
    pub trap_code: u8,
}

#[repr(align(64))]
pub struct ContainerMetricsSlot {
    pub(crate) invocations: AtomicU64,
    pub(crate) actions: [AtomicU64; CONTAINER_ACTION_BUCKETS],
    pub(crate) traps: [AtomicU64; CONTAINER_TRAP_BUCKETS],
    pub(crate) fuel_used_total: AtomicU64,
    pub(crate) host_calls_total: AtomicU64,
    pub(crate) dirty_pages_total: AtomicU64,
    pub(crate) log_bytes_total: AtomicU64,
    pub(crate) log_truncated_total: AtomicU64,
    pub(crate) dur_buckets: [AtomicU64; CONTAINER_DUR_BUCKETS],
}

impl Default for ContainerMetricsSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl ContainerMetricsSlot {
    pub const fn new() -> Self {
        Self {
            invocations: AtomicU64::new(0),
            actions: [const { AtomicU64::new(0) }; CONTAINER_ACTION_BUCKETS],
            traps: [const { AtomicU64::new(0) }; CONTAINER_TRAP_BUCKETS],
            fuel_used_total: AtomicU64::new(0),
            host_calls_total: AtomicU64::new(0),
            dirty_pages_total: AtomicU64::new(0),
            log_bytes_total: AtomicU64::new(0),
            log_truncated_total: AtomicU64::new(0),
            dur_buckets: [const { AtomicU64::new(0) }; CONTAINER_DUR_BUCKETS],
        }
    }

    #[inline(always)]
    pub fn record(&self, c: &ContainerCompletion) {
        self.invocations.fetch_add(1, Ordering::Relaxed);
        let action_idx = (c.action_code as usize).min(CONTAINER_ACTION_BUCKETS - 1);
        self.actions[action_idx].fetch_add(1, Ordering::Relaxed);

        if c.trap_code != 0 {
            let trap_idx = (c.trap_code as usize).min(CONTAINER_TRAP_BUCKETS - 1);
            self.traps[trap_idx].fetch_add(1, Ordering::Relaxed);
        }
        if c.fuel_used > 0 {
            self.fuel_used_total
                .fetch_add(c.fuel_used, Ordering::Relaxed);
        }
        if c.host_calls > 0 {
            self.host_calls_total
                .fetch_add(c.host_calls as u64, Ordering::Relaxed);
        }
        if c.dirty_pages > 0 {
            self.dirty_pages_total
                .fetch_add(c.dirty_pages as u64, Ordering::Relaxed);
        }
        if c.log_bytes > 0 {
            self.log_bytes_total
                .fetch_add(c.log_bytes as u64, Ordering::Relaxed);
        }
        if c.log_truncated {
            self.log_truncated_total.fetch_add(1, Ordering::Relaxed);
        }

        let dur_idx = if c.duration_ns <= 1_000 {
            0
        } else if c.duration_ns <= 5_000 {
            1
        } else if c.duration_ns <= 20_000 {
            2
        } else if c.duration_ns <= 100_000 {
            3
        } else if c.duration_ns <= 500_000 {
            4
        } else if c.duration_ns <= 2_000_000 {
            5
        } else if c.duration_ns <= 10_000_000 {
            6
        } else {
            7
        };
        self.dur_buckets[dur_idx].fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerMetricsSnapshot {
    pub invocations: u64,
    pub actions: [u64; CONTAINER_ACTION_BUCKETS],
    pub traps: [u64; CONTAINER_TRAP_BUCKETS],
    pub fuel_used_total: u64,
    pub host_calls_total: u64,
    pub dirty_pages_total: u64,
    pub log_bytes_total: u64,
    pub log_truncated_total: u64,
    pub duration_le_1us: u64,
    pub duration_le_5us: u64,
    pub duration_le_20us: u64,
    pub duration_le_100us: u64,
    pub duration_le_500us: u64,
    pub duration_le_2ms: u64,
    pub duration_le_10ms: u64,
    pub duration_gt_10ms: u64,
}

impl ContainerMetricsSnapshot {
    #[inline]
    pub fn total_traps(&self) -> u64 {
        let mut sum = 0u64;
        let mut i = 1;
        while i < CONTAINER_TRAP_BUCKETS {
            sum = sum.saturating_add(self.traps[i]);
            i += 1;
        }
        sum
    }

    #[inline]
    pub fn delta_since(&self, prev: &Self) -> Self {
        let mut actions = [0u64; CONTAINER_ACTION_BUCKETS];
        let mut i = 0;
        while i < CONTAINER_ACTION_BUCKETS {
            actions[i] = self.actions[i].saturating_sub(prev.actions[i]);
            i += 1;
        }
        let mut traps = [0u64; CONTAINER_TRAP_BUCKETS];
        let mut j = 0;
        while j < CONTAINER_TRAP_BUCKETS {
            traps[j] = self.traps[j].saturating_sub(prev.traps[j]);
            j += 1;
        }
        Self {
            invocations: self.invocations.saturating_sub(prev.invocations),
            actions,
            traps,
            fuel_used_total: self.fuel_used_total.saturating_sub(prev.fuel_used_total),
            host_calls_total: self.host_calls_total.saturating_sub(prev.host_calls_total),
            dirty_pages_total: self
                .dirty_pages_total
                .saturating_sub(prev.dirty_pages_total),
            log_bytes_total: self.log_bytes_total.saturating_sub(prev.log_bytes_total),
            log_truncated_total: self
                .log_truncated_total
                .saturating_sub(prev.log_truncated_total),
            duration_le_1us: self.duration_le_1us.saturating_sub(prev.duration_le_1us),
            duration_le_5us: self.duration_le_5us.saturating_sub(prev.duration_le_5us),
            duration_le_20us: self.duration_le_20us.saturating_sub(prev.duration_le_20us),
            duration_le_100us: self
                .duration_le_100us
                .saturating_sub(prev.duration_le_100us),
            duration_le_500us: self
                .duration_le_500us
                .saturating_sub(prev.duration_le_500us),
            duration_le_2ms: self.duration_le_2ms.saturating_sub(prev.duration_le_2ms),
            duration_le_10ms: self.duration_le_10ms.saturating_sub(prev.duration_le_10ms),
            duration_gt_10ms: self.duration_gt_10ms.saturating_sub(prev.duration_gt_10ms),
        }
    }
}
