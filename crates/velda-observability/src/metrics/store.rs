use std::sync::atomic::Ordering;

use velda_core::Reason;
use velda_core::lut::PipeKind;
use velda_core::memory::{ArenaRegion, FLAG_LOCAL, PAGE_SIZE, register_global_owner};
pub use velda_core::worker::{
    current_core_lane as current_worker_lane, set_current_core_lane as set_current_worker_lane,
};

use super::container::{
    CONTAINER_ACTION_BUCKETS, CONTAINER_DUR_BUCKETS, CONTAINER_TRAP_BUCKETS, ContainerCompletion,
    ContainerMetricsSlot, ContainerMetricsSnapshot,
};
use super::counter::{PIPELINE_COUNTERS_LEN, add_pipeline_counters};
use super::global::GlobalMetrics;
use super::pool::PoolMetrics;
use super::slot::{
    IDX_BYTES_RX, IDX_BYTES_TX, IDX_DUR_1MS, IDX_DUR_5MS, IDX_DUR_10MS, IDX_DUR_50MS,
    IDX_DUR_250MS, IDX_DUR_1000MS, IDX_DUR_INF, IDX_TTFB_1MS, IDX_TTFB_5MS, IDX_TTFB_10MS,
    IDX_TTFB_50MS, IDX_TTFB_250MS, IDX_TTFB_INF, PipelineSlot,
};
use super::snapshot::{GlobalSnapshot, MetricsSnapshot, PipelineSnapshot};
use super::types::StreamCompletion;

pub const MAX_METRIC_WORKERS: usize = 128;

pub const TOTAL_PIPELINE_SLOTS: usize = PipeKind::COUNT;

const _: () = assert!(!std::mem::needs_drop::<PipelineSlot>());
const _: () = assert!(!std::mem::needs_drop::<ContainerMetricsSlot>());
const _: () = assert!(PAGE_SIZE.is_multiple_of(std::mem::align_of::<PipelineSlot>()));
const _: () = assert!(PAGE_SIZE.is_multiple_of(std::mem::align_of::<ContainerMetricsSlot>()));

type CoreSlotRow = [PipelineSlot; TOTAL_PIPELINE_SLOTS];

pub struct MetricsStore {
    slots: ArenaRegion<CoreSlotRow>,
    container_slots: ArenaRegion<ContainerMetricsSlot>,
    global: GlobalMetrics,
    pool: PoolMetrics,
}

impl Default for MetricsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsStore {
    pub fn new() -> Self {
        let detected_cores = velda_core::hardware::global_hardware_topology()
            .cpu
            .available_cores;
        Self::with_cores(detected_cores)
    }

    pub fn with_cores(active_cores: usize) -> Self {
        let cores = active_cores.clamp(1, MAX_METRIC_WORKERS);
        let owner = register_global_owner("metrics_store");
        let slots = ArenaRegion::<CoreSlotRow>::zeroed(owner, cores, FLAG_LOCAL);
        let container_owner = register_global_owner("container_metrics");
        let container_slots =
            ArenaRegion::<ContainerMetricsSlot>::zeroed(container_owner, cores, FLAG_LOCAL);

        Self {
            slots,
            container_slots,
            global: GlobalMetrics::new(),
            pool: PoolMetrics::new(),
        }
    }

    #[inline(always)]
    fn core_slots(&self) -> &[CoreSlotRow] {
        self.slots.as_slice()
    }

    #[inline(always)]
    pub fn active_cores(&self) -> usize {
        self.slots.len()
    }

    #[inline(always)]
    pub const fn slot_index(pipe: PipeKind) -> usize {
        pipe as usize
    }

    #[inline(always)]
    pub const fn decode_slot_index(index: usize) -> Option<PipeKind> {
        PipeKind::from_u8(index as u8)
    }

    #[cold]
    #[inline(never)]
    fn wrap_core_idx(core_id: usize, len: usize) -> usize {
        core_id % len
    }

    #[inline(always)]
    pub fn slot_on_core(&self, core_id: usize, pipe: PipeKind) -> &PipelineSlot {
        let len = self.slots.len();
        let core_idx = if core_id < len {
            core_id
        } else {
            Self::wrap_core_idx(core_id, len)
        };
        let idx = pipe as usize;
        // SAFETY: `self.slots.len() >= 1` so `core_idx < self.slots.len()`, and `idx < PipeKind::COUNT == TOTAL_PIPELINE_SLOTS`.
        unsafe { self.core_slots().get_unchecked(core_idx).get_unchecked(idx) }
    }

    #[inline(always)]
    pub fn slot(&self, pipe: PipeKind) -> &PipelineSlot {
        self.slot_on_core(current_worker_lane(), pipe)
    }

    #[inline(always)]
    pub fn global(&self) -> &GlobalMetrics {
        &self.global
    }

    #[inline(always)]
    pub fn pool(&self) -> &PoolMetrics {
        &self.pool
    }

    #[inline(always)]
    pub fn container_slot_on_core(&self, core_id: usize) -> &ContainerMetricsSlot {
        let len = self.container_slots.len();
        let core_idx = if core_id < len {
            core_id
        } else {
            Self::wrap_core_idx(core_id, len)
        };
        // SAFETY: `container_slots.len() >= 1`, so `core_idx < container_slots.len()`.
        unsafe { self.container_slots.as_slice().get_unchecked(core_idx) }
    }

    #[inline(always)]
    pub fn record_container_completion(&self, completion: &ContainerCompletion) {
        self.container_slot_on_core(current_worker_lane())
            .record(completion);
    }

    #[inline(always)]
    pub fn record_container_completion_on_core(
        &self,
        core_id: usize,
        completion: &ContainerCompletion,
    ) {
        self.container_slot_on_core(core_id).record(completion);
    }

    #[inline(always)]
    pub fn record_stream_start(&self, pipe: PipeKind) {
        self.slot(pipe).stream_started();
    }

    #[inline(always)]
    pub fn record_stream_start_on_core(&self, core_id: usize, pipe: PipeKind) {
        self.slot_on_core(core_id, pipe).stream_started();
    }

    #[inline(always)]
    pub fn record_stream_completion(&self, pipe: PipeKind, completion: StreamCompletion) {
        let target_slot = self.slot(pipe);
        target_slot.stream_ended();
        target_slot.record_completion(&completion);
    }

    #[inline(always)]
    pub fn record_early_completion(&self, pipe: PipeKind, completion: StreamCompletion) {
        self.slot(pipe).record_completion(&completion);
    }

    #[inline(always)]
    pub fn record_stream_completion_on_core(
        &self,
        core_id: usize,
        pipe: PipeKind,
        completion: StreamCompletion,
    ) {
        let target_slot = self.slot_on_core(core_id, pipe);
        target_slot.stream_ended();
        target_slot.record_completion(&completion);
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        let mut slot_totals = [[0u64; PIPELINE_COUNTERS_LEN]; TOTAL_PIPELINE_SLOTS];
        let mut status_masks = [0u64; TOTAL_PIPELINE_SLOTS];
        let mut status_totals = [[0u64; Reason::COUNT]; TOTAL_PIPELINE_SLOTS];
        let mut active_streams = [0i64; TOTAL_PIPELINE_SLOTS];

        for core_shard in self.core_slots() {
            for pipe_idx in 0..TOTAL_PIPELINE_SLOTS {
                let slot = &core_shard[pipe_idx];
                let mask = slot.status_mask.load(Ordering::Relaxed);
                let active = slot.active_streams.load(Ordering::Relaxed);
                if mask == 0 && active == 0 {
                    continue;
                }
                active_streams[pipe_idx] += active;
                if mask != 0 {
                    status_masks[pipe_idx] |= mask;
                    slot.accumulate_status_counts(mask, &mut status_totals[pipe_idx]);
                }
                let mut temp = [0u64; PIPELINE_COUNTERS_LEN];
                slot.load_counters(&mut temp);
                add_pipeline_counters(&mut slot_totals[pipe_idx], &temp);
            }
        }

        let mut pipelines = Vec::with_capacity(TOTAL_PIPELINE_SLOTS);
        for &pipe in &PipeKind::ALL {
            let pipe_idx = pipe as usize;
            let aggregated = &slot_totals[pipe_idx];

            let d0 = aggregated[IDX_DUR_1MS];
            let d1 = aggregated[IDX_DUR_5MS];
            let d2 = aggregated[IDX_DUR_10MS];
            let d3 = aggregated[IDX_DUR_50MS];
            let d4 = aggregated[IDX_DUR_250MS];
            let d5 = aggregated[IDX_DUR_1000MS];
            let d6 = aggregated[IDX_DUR_INF];

            let dur_1 = d0;
            let dur_5 = dur_1.saturating_add(d1);
            let dur_10 = dur_5.saturating_add(d2);
            let dur_50 = dur_10.saturating_add(d3);
            let dur_250 = dur_50.saturating_add(d4);
            let dur_1000 = dur_250.saturating_add(d5);
            let dur_inf = d6;

            let t0 = aggregated[IDX_TTFB_1MS];
            let t1 = aggregated[IDX_TTFB_5MS];
            let t2 = aggregated[IDX_TTFB_10MS];
            let t3 = aggregated[IDX_TTFB_50MS];
            let t4 = aggregated[IDX_TTFB_250MS];
            let t5 = aggregated[IDX_TTFB_INF];

            let ttfb_1 = t0;
            let ttfb_5 = ttfb_1.saturating_add(t1);
            let ttfb_10 = ttfb_5.saturating_add(t2);
            let ttfb_50 = ttfb_10.saturating_add(t3);
            let ttfb_250 = ttfb_50.saturating_add(t4);
            let ttfb_inf = t5;

            pipelines.push(PipelineSnapshot {
                pipe,
                status_mask: status_masks[pipe_idx],
                status_counts: status_totals[pipe_idx],
                active_streams: active_streams[pipe_idx],
                bytes_rx: aggregated[IDX_BYTES_RX],
                bytes_tx: aggregated[IDX_BYTES_TX],
                duration_le_1ms: dur_1,
                duration_le_5ms: dur_5,
                duration_le_10ms: dur_10,
                duration_le_50ms: dur_50,
                duration_le_250ms: dur_250,
                duration_le_1000ms: dur_1000,
                duration_gt_1000ms: dur_inf,
                ttfb_le_1ms: ttfb_1,
                ttfb_le_5ms: ttfb_5,
                ttfb_le_10ms: ttfb_10,
                ttfb_le_50ms: ttfb_50,
                ttfb_le_250ms: ttfb_250,
                ttfb_gt_250ms: ttfb_inf,
            });
        }

        let global = GlobalSnapshot {
            connections_total: self.global.connections_total.load(Ordering::Relaxed),
            connections_active: self.global.connections_active.load(Ordering::Relaxed),
            connections_rejected: self.global.connections_rejected.load(Ordering::Relaxed),
            tls_handshakes_total: self.global.tls_handshakes_total.load(Ordering::Relaxed),
            tls_handshake_errors: self.global.tls_handshake_errors.load(Ordering::Relaxed),
            h2_rst_stream_total: self.global.h2_rst_stream_total.load(Ordering::Relaxed),
            config_reloads_total: self.global.config_reloads_total.load(Ordering::Relaxed),
            config_reload_errors: self.global.config_reload_errors.load(Ordering::Relaxed),
        };

        let mut c_invocations = 0u64;
        let mut c_actions = [0u64; CONTAINER_ACTION_BUCKETS];
        let mut c_traps = [0u64; CONTAINER_TRAP_BUCKETS];
        let mut c_fuel = 0u64;
        let mut c_host_calls = 0u64;
        let mut c_dirty_pages = 0u64;
        let mut c_log_bytes = 0u64;
        let mut c_log_truncated = 0u64;
        let mut c_dur = [0u64; CONTAINER_DUR_BUCKETS];

        for c_slot in self.container_slots.as_slice() {
            let inv = c_slot.invocations.load(Ordering::Relaxed);
            if inv == 0 {
                continue;
            }
            c_invocations = c_invocations.saturating_add(inv);
            for (i, dst) in c_actions.iter_mut().enumerate() {
                *dst = dst.saturating_add(c_slot.actions[i].load(Ordering::Relaxed));
            }
            for (i, dst) in c_traps.iter_mut().enumerate() {
                *dst = dst.saturating_add(c_slot.traps[i].load(Ordering::Relaxed));
            }
            c_fuel = c_fuel.saturating_add(c_slot.fuel_used_total.load(Ordering::Relaxed));
            c_host_calls =
                c_host_calls.saturating_add(c_slot.host_calls_total.load(Ordering::Relaxed));
            c_dirty_pages =
                c_dirty_pages.saturating_add(c_slot.dirty_pages_total.load(Ordering::Relaxed));
            c_log_bytes =
                c_log_bytes.saturating_add(c_slot.log_bytes_total.load(Ordering::Relaxed));
            c_log_truncated =
                c_log_truncated.saturating_add(c_slot.log_truncated_total.load(Ordering::Relaxed));
            for (i, dst) in c_dur.iter_mut().enumerate() {
                *dst = dst.saturating_add(c_slot.dur_buckets[i].load(Ordering::Relaxed));
            }
        }

        let cd0 = c_dur[0];
        let cd1 = cd0.saturating_add(c_dur[1]);
        let cd2 = cd1.saturating_add(c_dur[2]);
        let cd3 = cd2.saturating_add(c_dur[3]);
        let cd4 = cd3.saturating_add(c_dur[4]);
        let cd5 = cd4.saturating_add(c_dur[5]);
        let cd6 = cd5.saturating_add(c_dur[6]);

        let container = ContainerMetricsSnapshot {
            invocations: c_invocations,
            actions: c_actions,
            traps: c_traps,
            fuel_used_total: c_fuel,
            host_calls_total: c_host_calls,
            dirty_pages_total: c_dirty_pages,
            log_bytes_total: c_log_bytes,
            log_truncated_total: c_log_truncated,
            duration_le_1us: cd0,
            duration_le_5us: cd1,
            duration_le_20us: cd2,
            duration_le_100us: cd3,
            duration_le_500us: cd4,
            duration_le_2ms: cd5,
            duration_le_10ms: cd6,
            duration_gt_10ms: c_dur[7],
        };

        MetricsSnapshot {
            captured_at_nanos: velda_core::clock::now_unix_nanos(),
            pipelines,
            global,
            pool: self.pool.snapshot(),
            container,
        }
    }
}

static GLOBAL_METRICS: std::sync::OnceLock<std::sync::Arc<MetricsStore>> =
    std::sync::OnceLock::new();

pub fn global_metrics() -> std::sync::Arc<MetricsStore> {
    GLOBAL_METRICS
        .get_or_init(|| std::sync::Arc::new(MetricsStore::new()))
        .clone()
}

pub fn init_global_metrics(
    metrics: std::sync::Arc<MetricsStore>,
) -> Result<(), std::sync::Arc<MetricsStore>> {
    GLOBAL_METRICS.set(metrics)
}
