use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use crate::current_shard_id;

#[repr(align(64))]
#[derive(Debug, Default)]
struct ShardCounter {
    active_connections: AtomicI32,
    inflight_requests: AtomicI32,
}

#[repr(align(64))]
#[derive(Debug, Default)]
struct LatencyTracker {
    ewma_nanos: AtomicU64,
}

#[repr(align(64))]
#[derive(Debug)]
pub struct EndpointMetrics {
    shards: Box<[ShardCounter]>,
    latency: LatencyTracker,
}

impl Default for EndpointMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl EndpointMetrics {
    #[inline]
    pub fn new() -> Self {
        Self::with_workers(velda_core::hardware::global_hardware_topology().worker_threads)
    }

    pub fn with_workers(workers: usize) -> Self {
        let count = match workers {
            0..=4 => workers.max(1).next_power_of_two(),
            5..=16 => workers.next_power_of_two(),
            17..=64 => 16,
            _ => 32,
        };
        let shards = (0..count)
            .map(|_| ShardCounter {
                active_connections: AtomicI32::new(0),
                inflight_requests: AtomicI32::new(0),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            shards,
            latency: LatencyTracker {
                ewma_nanos: AtomicU64::new(0),
            },
        }
    }

    #[inline]
    pub fn active_connections(&self) -> u32 {
        let len = self.shards.len();
        if len == 1 {
            return self.shards[0]
                .active_connections
                .load(Ordering::Relaxed)
                .max(0) as u32;
        }
        let chunks = len / 4;
        let mut sum0 = 0i64;
        let mut sum1 = 0i64;
        let mut sum2 = 0i64;
        let mut sum3 = 0i64;
        for i in 0..chunks {
            let base = i * 4;
            sum0 += self.shards[base].active_connections.load(Ordering::Relaxed) as i64;
            sum1 += self.shards[base + 1]
                .active_connections
                .load(Ordering::Relaxed) as i64;
            sum2 += self.shards[base + 2]
                .active_connections
                .load(Ordering::Relaxed) as i64;
            sum3 += self.shards[base + 3]
                .active_connections
                .load(Ordering::Relaxed) as i64;
        }
        let mut sum = (sum0 + sum1) + (sum2 + sum3);
        for s in &self.shards[chunks * 4..len] {
            sum += s.active_connections.load(Ordering::Relaxed) as i64;
        }
        sum.max(0) as u32
    }

    #[inline]
    pub fn inc_active(&self) {
        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        self.shards[shard_idx]
            .active_connections
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn dec_active(&self) {
        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        self.shards[shard_idx]
            .active_connections
            .fetch_sub(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn inflight_requests(&self) -> u32 {
        let len = self.shards.len();
        if len == 1 {
            return self.shards[0]
                .inflight_requests
                .load(Ordering::Relaxed)
                .max(0) as u32;
        }
        let chunks = len / 4;
        let mut sum0 = 0i64;
        let mut sum1 = 0i64;
        let mut sum2 = 0i64;
        let mut sum3 = 0i64;
        for i in 0..chunks {
            let base = i * 4;
            sum0 += self.shards[base].inflight_requests.load(Ordering::Relaxed) as i64;
            sum1 += self.shards[base + 1]
                .inflight_requests
                .load(Ordering::Relaxed) as i64;
            sum2 += self.shards[base + 2]
                .inflight_requests
                .load(Ordering::Relaxed) as i64;
            sum3 += self.shards[base + 3]
                .inflight_requests
                .load(Ordering::Relaxed) as i64;
        }
        let mut sum = (sum0 + sum1) + (sum2 + sum3);
        for s in &self.shards[chunks * 4..len] {
            sum += s.inflight_requests.load(Ordering::Relaxed) as i64;
        }
        sum.max(0) as u32
    }

    #[inline]
    pub fn total_load(&self) -> u32 {
        let len = self.shards.len();
        if len == 1 {
            let act = self.shards[0].active_connections.load(Ordering::Relaxed) as i64;
            let inf = self.shards[0].inflight_requests.load(Ordering::Relaxed) as i64;
            return (act + inf).max(0) as u32;
        }
        let chunks = len / 4;
        let mut sum0 = 0i64;
        let mut sum1 = 0i64;
        let mut sum2 = 0i64;
        let mut sum3 = 0i64;
        for i in 0..chunks {
            let base = i * 4;
            sum0 += self.shards[base].active_connections.load(Ordering::Relaxed) as i64
                + self.shards[base].inflight_requests.load(Ordering::Relaxed) as i64;
            sum1 += self.shards[base + 1]
                .active_connections
                .load(Ordering::Relaxed) as i64
                + self.shards[base + 1]
                    .inflight_requests
                    .load(Ordering::Relaxed) as i64;
            sum2 += self.shards[base + 2]
                .active_connections
                .load(Ordering::Relaxed) as i64
                + self.shards[base + 2]
                    .inflight_requests
                    .load(Ordering::Relaxed) as i64;
            sum3 += self.shards[base + 3]
                .active_connections
                .load(Ordering::Relaxed) as i64
                + self.shards[base + 3]
                    .inflight_requests
                    .load(Ordering::Relaxed) as i64;
        }
        let mut sum = (sum0 + sum1) + (sum2 + sum3);
        for s in &self.shards[chunks * 4..len] {
            sum += s.active_connections.load(Ordering::Relaxed) as i64
                + s.inflight_requests.load(Ordering::Relaxed) as i64;
        }
        sum.max(0) as u32
    }

    #[inline]
    pub fn inc_inflight(&self) {
        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        self.shards[shard_idx]
            .inflight_requests
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn dec_inflight(&self) {
        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        self.shards[shard_idx]
            .inflight_requests
            .fetch_sub(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn latency_ewma_nanos(&self) -> u64 {
        self.latency.ewma_nanos.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_active_connections(&self, val: u32) {
        for s in &self.shards {
            s.active_connections.store(0, Ordering::Relaxed);
        }
        self.shards[0]
            .active_connections
            .store(val as i32, Ordering::Relaxed);
    }

    #[inline]
    pub fn set_inflight_requests(&self, val: u32) {
        for s in &self.shards {
            s.inflight_requests.store(0, Ordering::Relaxed);
        }
        self.shards[0]
            .inflight_requests
            .store(val as i32, Ordering::Relaxed);
    }

    #[inline]
    pub fn set_latency_ewma_nanos(&self, val: u64) {
        self.latency.ewma_nanos.store(val, Ordering::Relaxed);
    }

    pub fn record_latency_nanos(&self, current_nanos: u64) {
        let mut prev = self.latency.ewma_nanos.load(Ordering::Relaxed);
        for _ in 0..3 {
            let next = if prev == 0 {
                current_nanos
            } else {
                ((prev * 7) + current_nanos) / 8
            };

            match self.latency.ewma_nanos.compare_exchange_weak(
                prev,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => prev = actual,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_scaling() {
        assert_eq!(EndpointMetrics::with_workers(1).shards.len(), 1);
        assert_eq!(EndpointMetrics::with_workers(4).shards.len(), 4);
        assert_eq!(EndpointMetrics::with_workers(8).shards.len(), 8);
        assert_eq!(EndpointMetrics::with_workers(16).shards.len(), 16);
        assert_eq!(EndpointMetrics::with_workers(32).shards.len(), 16);
        assert_eq!(EndpointMetrics::with_workers(64).shards.len(), 16);
        assert_eq!(EndpointMetrics::with_workers(128).shards.len(), 32);
    }

    #[test]
    fn counters_balance() {
        let m = EndpointMetrics::with_workers(4);
        assert_eq!(m.active_connections(), 0);
        assert_eq!(m.inflight_requests(), 0);

        m.inc_active();
        m.inc_inflight();
        assert_eq!(m.active_connections(), 1);
        assert_eq!(m.inflight_requests(), 1);

        m.dec_active();
        m.dec_inflight();
        assert_eq!(m.active_connections(), 0);
        assert_eq!(m.inflight_requests(), 0);
    }
}
