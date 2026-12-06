use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use super::snapshot::PoolSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum EvictionReason {
    IdleTimeout = 0,
    MaxLifetime = 1,
    Goaway = 2,
    Unhealthy = 3,
    CapacityExceeded = 4,
}

impl EvictionReason {
    #[inline(always)]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::IdleTimeout => "idle_timeout",
            Self::MaxLifetime => "max_lifetime",
            Self::Goaway => "goaway",
            Self::Unhealthy => "unhealthy",
            Self::CapacityExceeded => "capacity_exceeded",
        }
    }
}

#[repr(align(64))]
pub struct PoolMetrics {
    pub pool_containers_total: AtomicU64,
    pub connections_idle: AtomicU64,
    pub connections_leased: AtomicI64,
    pub connections_multiplexed: AtomicU64,
    pub multiplexed_active_streams: AtomicI64,

    pub lease_hits_total: AtomicU64,
    pub lease_misses_total: AtomicU64,
    pub lease_timeouts_total: AtomicU64,
    pub lease_releases_total: AtomicU64,

    pub connections_created_total: AtomicU64,
    pub evictions_idle_timeout: AtomicU64,
    pub evictions_max_lifetime: AtomicU64,
    pub evictions_goaway: AtomicU64,
    pub evictions_unhealthy: AtomicU64,
    pub evictions_capacity_exceeded: AtomicU64,

    pub lifespan_b0_le_5s: AtomicU64,
    pub lifespan_b1_le_30s: AtomicU64,
    pub lifespan_b2_le_5m: AtomicU64,
    pub lifespan_b3_le_30m: AtomicU64,
    pub lifespan_b4_le_1h: AtomicU64,
    pub lifespan_b5_gt_1h: AtomicU64,
}

impl Default for PoolMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl PoolMetrics {
    pub const fn new() -> Self {
        Self {
            pool_containers_total: AtomicU64::new(0),
            connections_idle: AtomicU64::new(0),
            connections_leased: AtomicI64::new(0),
            connections_multiplexed: AtomicU64::new(0),
            multiplexed_active_streams: AtomicI64::new(0),
            lease_hits_total: AtomicU64::new(0),
            lease_misses_total: AtomicU64::new(0),
            lease_timeouts_total: AtomicU64::new(0),
            lease_releases_total: AtomicU64::new(0),
            connections_created_total: AtomicU64::new(0),
            evictions_idle_timeout: AtomicU64::new(0),
            evictions_max_lifetime: AtomicU64::new(0),
            evictions_goaway: AtomicU64::new(0),
            evictions_unhealthy: AtomicU64::new(0),
            evictions_capacity_exceeded: AtomicU64::new(0),
            lifespan_b0_le_5s: AtomicU64::new(0),
            lifespan_b1_le_30s: AtomicU64::new(0),
            lifespan_b2_le_5m: AtomicU64::new(0),
            lifespan_b3_le_30m: AtomicU64::new(0),
            lifespan_b4_le_1h: AtomicU64::new(0),
            lifespan_b5_gt_1h: AtomicU64::new(0),
        }
    }

    #[inline(always)]
    pub fn record_hit(&self) {
        self.lease_hits_total.fetch_add(1, Ordering::Relaxed);
        self.connections_leased.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_miss(&self) {
        self.lease_misses_total.fetch_add(1, Ordering::Relaxed);
        self.connections_leased.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_timeout(&self) {
        self.lease_timeouts_total.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_release(&self) {
        self.lease_releases_total.fetch_add(1, Ordering::Relaxed);
        self.connections_leased.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_lease_dropped(&self) {
        self.connections_leased.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_connection_created(&self) {
        self.connections_created_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_eviction(&self, reason: EvictionReason, lifespan_ns: u64) {
        match reason {
            EvictionReason::IdleTimeout => {
                self.evictions_idle_timeout.fetch_add(1, Ordering::Relaxed);
            }
            EvictionReason::MaxLifetime => {
                self.evictions_max_lifetime.fetch_add(1, Ordering::Relaxed);
            }
            EvictionReason::Goaway => {
                self.evictions_goaway.fetch_add(1, Ordering::Relaxed);
            }
            EvictionReason::Unhealthy => {
                self.evictions_unhealthy.fetch_add(1, Ordering::Relaxed);
            }
            EvictionReason::CapacityExceeded => {
                self.evictions_capacity_exceeded
                    .fetch_add(1, Ordering::Relaxed);
            }
        }

        if lifespan_ns <= 5_000_000_000 {
            self.lifespan_b0_le_5s.fetch_add(1, Ordering::Relaxed);
        } else if lifespan_ns <= 30_000_000_000 {
            self.lifespan_b1_le_30s.fetch_add(1, Ordering::Relaxed);
        } else if lifespan_ns <= 300_000_000_000 {
            self.lifespan_b2_le_5m.fetch_add(1, Ordering::Relaxed);
        } else if lifespan_ns <= 1_800_000_000_000 {
            self.lifespan_b3_le_30m.fetch_add(1, Ordering::Relaxed);
        } else if lifespan_ns <= 3_600_000_000_000 {
            self.lifespan_b4_le_1h.fetch_add(1, Ordering::Relaxed);
        } else {
            self.lifespan_b5_gt_1h.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn set_pool_containers(&self, count: u64) {
        self.pool_containers_total.store(count, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn set_idle_connections(&self, count: u64) {
        self.connections_idle.store(count, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn set_multiplexed_connections(&self, count: u64) {
        self.connections_multiplexed.store(count, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn mux_stream_started(&self) {
        self.multiplexed_active_streams
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn mux_stream_ended(&self) {
        self.multiplexed_active_streams
            .fetch_sub(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> PoolSnapshot {
        let l0 = self.lifespan_b0_le_5s.load(Ordering::Relaxed);
        let l1 = self.lifespan_b1_le_30s.load(Ordering::Relaxed);
        let l2 = self.lifespan_b2_le_5m.load(Ordering::Relaxed);
        let l3 = self.lifespan_b3_le_30m.load(Ordering::Relaxed);
        let l4 = self.lifespan_b4_le_1h.load(Ordering::Relaxed);
        let l5 = self.lifespan_b5_gt_1h.load(Ordering::Relaxed);

        let lifespan_le_5s = l0;
        let lifespan_le_30s = lifespan_le_5s.saturating_add(l1);
        let lifespan_le_5m = lifespan_le_30s.saturating_add(l2);
        let lifespan_le_30m = lifespan_le_5m.saturating_add(l3);
        let lifespan_le_1h = lifespan_le_30m.saturating_add(l4);

        PoolSnapshot {
            pool_containers_total: self.pool_containers_total.load(Ordering::Relaxed),
            connections_idle: self.connections_idle.load(Ordering::Relaxed),
            connections_leased: self.connections_leased.load(Ordering::Relaxed),
            connections_multiplexed: self.connections_multiplexed.load(Ordering::Relaxed),
            multiplexed_active_streams: self.multiplexed_active_streams.load(Ordering::Relaxed),
            lease_hits_total: self.lease_hits_total.load(Ordering::Relaxed),
            lease_misses_total: self.lease_misses_total.load(Ordering::Relaxed),
            lease_timeouts_total: self.lease_timeouts_total.load(Ordering::Relaxed),
            lease_releases_total: self.lease_releases_total.load(Ordering::Relaxed),
            connections_created_total: self.connections_created_total.load(Ordering::Relaxed),
            evictions_idle_timeout: self.evictions_idle_timeout.load(Ordering::Relaxed),
            evictions_max_lifetime: self.evictions_max_lifetime.load(Ordering::Relaxed),
            evictions_goaway: self.evictions_goaway.load(Ordering::Relaxed),
            evictions_unhealthy: self.evictions_unhealthy.load(Ordering::Relaxed),
            evictions_capacity_exceeded: self.evictions_capacity_exceeded.load(Ordering::Relaxed),
            lifespan_le_5s,
            lifespan_le_30s,
            lifespan_le_5m,
            lifespan_le_30m,
            lifespan_le_1h,
            lifespan_gt_1h: l5,
        }
    }
}
