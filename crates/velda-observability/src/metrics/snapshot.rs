use velda_core::InternalStatus;
use velda_core::lut::PipeKind;

use super::counter::{PIPELINE_COUNTERS_LEN, PipelineMetricsTotals, add_status_counts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineSnapshot {
    pub pipe: PipeKind,

    pub status_mask: u64,
    pub status_counts: [u64; InternalStatus::COUNT],

    pub active_streams: i64,

    pub bytes_rx: u64,
    pub bytes_tx: u64,

    pub duration_le_1ms: u64,
    pub duration_le_5ms: u64,
    pub duration_le_10ms: u64,
    pub duration_le_50ms: u64,
    pub duration_le_250ms: u64,
    pub duration_le_1000ms: u64,
    pub duration_gt_1000ms: u64,

    pub ttfb_le_1ms: u64,
    pub ttfb_le_5ms: u64,
    pub ttfb_le_10ms: u64,
    pub ttfb_le_50ms: u64,
    pub ttfb_le_250ms: u64,
    pub ttfb_gt_250ms: u64,
}

impl PipelineSnapshot {
    #[inline(always)]
    pub const fn count(&self, status: InternalStatus) -> u64 {
        self.status_counts[status as usize]
    }

    #[inline]
    pub fn total_requests(&self) -> u64 {
        let mut sum = 0u64;
        let mut mask = self.status_mask;
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if idx < InternalStatus::COUNT {
                sum = sum.saturating_add(self.status_counts[idx]);
            }
        }
        sum
    }

    #[inline]
    pub fn success_rate_basis_points(&self) -> u32 {
        let total = self.total_requests();
        if total == 0 {
            10_000
        } else {
            let completed = self.status_counts[InternalStatus::Completed as usize];
            ((completed as u128 * 10_000) / total as u128) as u32
        }
    }

    #[inline]
    pub fn success_rate(&self) -> f64 {
        self.success_rate_basis_points() as f64 / 10_000.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlobalSnapshot {
    pub connections_total: u64,
    pub connections_active: i64,
    pub connections_rejected: u64,

    pub tls_handshakes_total: u64,
    pub tls_handshake_errors: u64,

    pub h2_rst_stream_total: u64,

    pub config_reloads_total: u64,
    pub config_reload_errors: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolSnapshot {
    pub pool_containers_total: u64,
    pub connections_idle: u64,
    pub connections_leased: i64,
    pub connections_multiplexed: u64,
    pub multiplexed_active_streams: i64,

    pub lease_hits_total: u64,
    pub lease_misses_total: u64,
    pub lease_timeouts_total: u64,
    pub lease_releases_total: u64,

    pub connections_created_total: u64,
    pub evictions_idle_timeout: u64,
    pub evictions_max_lifetime: u64,
    pub evictions_goaway: u64,
    pub evictions_unhealthy: u64,
    pub evictions_capacity_exceeded: u64,

    pub lifespan_le_5s: u64,
    pub lifespan_le_30s: u64,
    pub lifespan_le_5m: u64,
    pub lifespan_le_30m: u64,
    pub lifespan_le_1h: u64,
    pub lifespan_gt_1h: u64,
}

impl PoolSnapshot {
    #[inline(always)]
    pub fn total_lease_attempts(&self) -> u64 {
        self.lease_hits_total
            .saturating_add(self.lease_misses_total)
            .saturating_add(self.lease_timeouts_total)
    }

    #[inline]
    pub fn hit_rate_basis_points(&self) -> u32 {
        let attempts = self
            .lease_hits_total
            .saturating_add(self.lease_misses_total);
        if attempts == 0 {
            10_000
        } else {
            ((self.lease_hits_total as u128 * 10_000) / attempts as u128) as u32
        }
    }

    #[inline]
    pub fn hit_rate(&self) -> f64 {
        self.hit_rate_basis_points() as f64 / 10_000.0
    }

    #[inline(always)]
    pub fn total_evictions(&self) -> u64 {
        self.evictions_idle_timeout
            .saturating_add(self.evictions_max_lifetime)
            .saturating_add(self.evictions_goaway)
            .saturating_add(self.evictions_unhealthy)
            .saturating_add(self.evictions_capacity_exceeded)
    }

    #[inline(always)]
    pub fn total_lifespan_recorded(&self) -> u64 {
        self.lifespan_le_1h.saturating_add(self.lifespan_gt_1h)
    }

    #[inline]
    pub fn avg_streams_per_mux_conn_scaled(&self) -> u32 {
        if self.connections_multiplexed == 0 {
            0
        } else {
            let active = self.multiplexed_active_streams.max(0) as u128;
            ((active * 1_000) / self.connections_multiplexed as u128) as u32
        }
    }

    #[inline]
    pub fn avg_streams_per_mux_conn(&self) -> f64 {
        self.avg_streams_per_mux_conn_scaled() as f64 / 1_000.0
    }
}

#[derive(Debug, Clone)]
pub struct MetricsSnapshot {
    pub captured_at_nanos: u64,
    pub pipelines: Vec<PipelineSnapshot>,
    pub global: GlobalSnapshot,
    pub pool: PoolSnapshot,
}

impl MetricsSnapshot {
    #[inline]
    pub fn aggregate_pipelines(&self) -> PipelineMetricsTotals {
        let mut status_mask = 0u64;
        let mut status_counts = [0u64; InternalStatus::COUNT];
        let mut total_counters = [0u64; PIPELINE_COUNTERS_LEN];
        for p in &self.pipelines {
            if p.status_mask == 0 && p.bytes_rx == 0 && p.bytes_tx == 0 {
                continue;
            }
            if p.status_mask != 0 {
                status_mask |= p.status_mask;
                add_status_counts(&mut status_counts, &p.status_counts, p.status_mask);
            }
            let counters = [
                p.bytes_rx,
                p.bytes_tx,
                p.duration_le_1ms,
                p.duration_le_5ms,
                p.duration_le_10ms,
                p.duration_le_50ms,
                p.duration_le_250ms,
                p.duration_le_1000ms,
                p.duration_gt_1000ms,
                p.ttfb_le_1ms,
                p.ttfb_le_5ms,
                p.ttfb_le_10ms,
                p.ttfb_le_50ms,
                p.ttfb_le_250ms,
                p.ttfb_gt_250ms,
                0,
            ];
            super::counter::add_pipeline_counters(&mut total_counters, &counters);
        }
        PipelineMetricsTotals {
            status_mask,
            status_counts,
            bytes_rx: total_counters[0],
            bytes_tx: total_counters[1],
            duration_le_1ms: total_counters[2],
            duration_le_5ms: total_counters[3],
            duration_le_10ms: total_counters[4],
            duration_le_50ms: total_counters[5],
            duration_le_250ms: total_counters[6],
            duration_le_1000ms: total_counters[7],
            duration_gt_1000ms: total_counters[8],
            ttfb_le_1ms: total_counters[9],
            ttfb_le_5ms: total_counters[10],
            ttfb_le_10ms: total_counters[11],
            ttfb_le_50ms: total_counters[12],
            ttfb_le_250ms: total_counters[13],
            ttfb_gt_250ms: total_counters[14],
        }
    }

    #[inline]
    pub fn total_requests(&self) -> u64 {
        self.aggregate_pipelines().total_requests()
    }

    #[inline]
    pub fn total_active_streams(&self) -> i64 {
        self.pipelines.iter().map(|p| p.active_streams).sum()
    }

    pub fn find_pipeline(&self, pipe: PipeKind) -> Option<&PipelineSnapshot> {
        self.pipelines.iter().find(|p| p.pipe == pipe)
    }

    pub fn zero() -> Self {
        let mut pipelines = Vec::with_capacity(super::store::TOTAL_PIPELINE_SLOTS);
        for &pipe in &PipeKind::ALL {
            pipelines.push(PipelineSnapshot {
                pipe,
                status_mask: 0,
                status_counts: [0; InternalStatus::COUNT],
                active_streams: 0,
                bytes_rx: 0,
                bytes_tx: 0,
                duration_le_1ms: 0,
                duration_le_5ms: 0,
                duration_le_10ms: 0,
                duration_le_50ms: 0,
                duration_le_250ms: 0,
                duration_le_1000ms: 0,
                duration_gt_1000ms: 0,
                ttfb_le_1ms: 0,
                ttfb_le_5ms: 0,
                ttfb_le_10ms: 0,
                ttfb_le_50ms: 0,
                ttfb_le_250ms: 0,
                ttfb_gt_250ms: 0,
            });
        }
        Self {
            captured_at_nanos: velda_core::clock::now_unix_nanos(),
            pipelines,
            global: GlobalSnapshot::default(),
            pool: PoolSnapshot::default(),
        }
    }

    pub fn delta_since(&self, prev: &Self) -> Self {
        let pipelines = self
            .pipelines
            .iter()
            .enumerate()
            .map(|(i, curr)| {
                let Some(prev_p) = prev.pipelines.get(i).filter(|p| p.pipe == curr.pipe) else {
                    return *curr;
                };
                let mut delta_counts = [0u64; InternalStatus::COUNT];
                let mut delta_mask = 0u64;
                let mut m = curr.status_mask;
                while m != 0 {
                    let idx = m.trailing_zeros() as usize;
                    m &= m - 1;
                    if idx < InternalStatus::COUNT {
                        let d = curr.status_counts[idx].saturating_sub(prev_p.status_counts[idx]);
                        if d > 0 {
                            delta_counts[idx] = d;
                            delta_mask |= 1u64 << idx;
                        }
                    }
                }
                PipelineSnapshot {
                    pipe: curr.pipe,
                    status_mask: delta_mask,
                    status_counts: delta_counts,
                    active_streams: curr.active_streams,
                    bytes_rx: curr.bytes_rx.saturating_sub(prev_p.bytes_rx),
                    bytes_tx: curr.bytes_tx.saturating_sub(prev_p.bytes_tx),
                    duration_le_1ms: curr.duration_le_1ms.saturating_sub(prev_p.duration_le_1ms),
                    duration_le_5ms: curr.duration_le_5ms.saturating_sub(prev_p.duration_le_5ms),
                    duration_le_10ms: curr
                        .duration_le_10ms
                        .saturating_sub(prev_p.duration_le_10ms),
                    duration_le_50ms: curr
                        .duration_le_50ms
                        .saturating_sub(prev_p.duration_le_50ms),
                    duration_le_250ms: curr
                        .duration_le_250ms
                        .saturating_sub(prev_p.duration_le_250ms),
                    duration_le_1000ms: curr
                        .duration_le_1000ms
                        .saturating_sub(prev_p.duration_le_1000ms),
                    duration_gt_1000ms: curr
                        .duration_gt_1000ms
                        .saturating_sub(prev_p.duration_gt_1000ms),
                    ttfb_le_1ms: curr.ttfb_le_1ms.saturating_sub(prev_p.ttfb_le_1ms),
                    ttfb_le_5ms: curr.ttfb_le_5ms.saturating_sub(prev_p.ttfb_le_5ms),
                    ttfb_le_10ms: curr.ttfb_le_10ms.saturating_sub(prev_p.ttfb_le_10ms),
                    ttfb_le_50ms: curr.ttfb_le_50ms.saturating_sub(prev_p.ttfb_le_50ms),
                    ttfb_le_250ms: curr.ttfb_le_250ms.saturating_sub(prev_p.ttfb_le_250ms),
                    ttfb_gt_250ms: curr.ttfb_gt_250ms.saturating_sub(prev_p.ttfb_gt_250ms),
                }
            })
            .collect();

        Self {
            captured_at_nanos: self.captured_at_nanos,
            pipelines,
            global: GlobalSnapshot {
                connections_total: self
                    .global
                    .connections_total
                    .saturating_sub(prev.global.connections_total),
                connections_active: self.global.connections_active,
                connections_rejected: self
                    .global
                    .connections_rejected
                    .saturating_sub(prev.global.connections_rejected),
                tls_handshakes_total: self
                    .global
                    .tls_handshakes_total
                    .saturating_sub(prev.global.tls_handshakes_total),
                tls_handshake_errors: self
                    .global
                    .tls_handshake_errors
                    .saturating_sub(prev.global.tls_handshake_errors),
                h2_rst_stream_total: self
                    .global
                    .h2_rst_stream_total
                    .saturating_sub(prev.global.h2_rst_stream_total),
                config_reloads_total: self
                    .global
                    .config_reloads_total
                    .saturating_sub(prev.global.config_reloads_total),
                config_reload_errors: self
                    .global
                    .config_reload_errors
                    .saturating_sub(prev.global.config_reload_errors),
            },
            pool: PoolSnapshot {
                pool_containers_total: self.pool.pool_containers_total,
                connections_idle: self.pool.connections_idle,
                connections_leased: self.pool.connections_leased,
                connections_multiplexed: self.pool.connections_multiplexed,
                multiplexed_active_streams: self.pool.multiplexed_active_streams,
                lease_hits_total: self
                    .pool
                    .lease_hits_total
                    .saturating_sub(prev.pool.lease_hits_total),
                lease_misses_total: self
                    .pool
                    .lease_misses_total
                    .saturating_sub(prev.pool.lease_misses_total),
                lease_timeouts_total: self
                    .pool
                    .lease_timeouts_total
                    .saturating_sub(prev.pool.lease_timeouts_total),
                lease_releases_total: self
                    .pool
                    .lease_releases_total
                    .saturating_sub(prev.pool.lease_releases_total),
                connections_created_total: self
                    .pool
                    .connections_created_total
                    .saturating_sub(prev.pool.connections_created_total),
                evictions_idle_timeout: self
                    .pool
                    .evictions_idle_timeout
                    .saturating_sub(prev.pool.evictions_idle_timeout),
                evictions_max_lifetime: self
                    .pool
                    .evictions_max_lifetime
                    .saturating_sub(prev.pool.evictions_max_lifetime),
                evictions_goaway: self
                    .pool
                    .evictions_goaway
                    .saturating_sub(prev.pool.evictions_goaway),
                evictions_unhealthy: self
                    .pool
                    .evictions_unhealthy
                    .saturating_sub(prev.pool.evictions_unhealthy),
                evictions_capacity_exceeded: self
                    .pool
                    .evictions_capacity_exceeded
                    .saturating_sub(prev.pool.evictions_capacity_exceeded),
                lifespan_le_5s: self
                    .pool
                    .lifespan_le_5s
                    .saturating_sub(prev.pool.lifespan_le_5s),
                lifespan_le_30s: self
                    .pool
                    .lifespan_le_30s
                    .saturating_sub(prev.pool.lifespan_le_30s),
                lifespan_le_5m: self
                    .pool
                    .lifespan_le_5m
                    .saturating_sub(prev.pool.lifespan_le_5m),
                lifespan_le_30m: self
                    .pool
                    .lifespan_le_30m
                    .saturating_sub(prev.pool.lifespan_le_30m),
                lifespan_le_1h: self
                    .pool
                    .lifespan_le_1h
                    .saturating_sub(prev.pool.lifespan_le_1h),
                lifespan_gt_1h: self
                    .pool
                    .lifespan_gt_1h
                    .saturating_sub(prev.pool.lifespan_gt_1h),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::MetricsStore;

    #[test]
    fn snapshot_delta() {
        let store = MetricsStore::new();
        store.global().connection_opened();
        store.record_stream_start(PipeKind::BufferedH1H1);
        store.record_stream_completion(
            PipeKind::BufferedH1H1,
            crate::metrics::StreamCompletion::new(
                velda_core::InternalStatus::Completed,
                100,
                250,
                2_000_000,
                0,
            ),
        );

        let snap1 = store.snapshot();
        let d1 = snap1.delta_since(&MetricsSnapshot::zero());
        assert_eq!(d1.global.connections_total, 1);
        assert_eq!(d1.global.connections_active, 1);
        let p1 = d1.find_pipeline(PipeKind::BufferedH1H1).unwrap();
        assert_eq!(p1.count(InternalStatus::Completed), 1);
        assert_eq!(p1.status_mask, 1u64 << InternalStatus::Completed as u64);
        assert_eq!(p1.bytes_rx, 100);
        assert_eq!(p1.bytes_tx, 250);

        let snap2 = store.snapshot();
        let d2 = snap2.delta_since(&snap1);
        assert_eq!(d2.global.connections_total, 0);
        assert_eq!(d2.global.connections_active, 1);
        let p2 = d2.find_pipeline(PipeKind::BufferedH1H1).unwrap();
        assert_eq!(p2.status_mask, 0);
        assert_eq!(p2.count(InternalStatus::Completed), 0);
        assert_eq!(p2.bytes_rx, 0);
        assert_eq!(p2.bytes_tx, 0);

        store.global().connection_closed();
        store.record_stream_start(PipeKind::BufferedH1H1);
        store.record_stream_completion(
            PipeKind::BufferedH1H1,
            crate::metrics::StreamCompletion::new(
                velda_core::InternalStatus::RouteNotFound,
                50,
                75,
                3_000_000,
                0,
            ),
        );
        let snap3 = store.snapshot();
        let d3 = snap3.delta_since(&snap2);
        assert_eq!(d3.global.connections_active, 0);
        let p3 = d3.find_pipeline(PipeKind::BufferedH1H1).unwrap();
        assert_eq!(p3.status_mask, 1u64 << InternalStatus::RouteNotFound as u64);
        assert_eq!(p3.count(InternalStatus::Completed), 0);
        assert_eq!(p3.count(InternalStatus::RouteNotFound), 1);
        assert_eq!(p3.bytes_rx, 50);
        assert_eq!(p3.bytes_tx, 75);
    }
}
