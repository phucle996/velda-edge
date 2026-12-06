use std::ptr::NonNull;
use std::sync::atomic::Ordering;

use velda_core::InternalStatus;
use velda_core::lut::PipeKind;
use velda_core::memory::{
    ContiguousRegion, PAGE_SIZE, alloc_contiguous_or_dedicated, register_global_owner,
};

use crate::worker_tls::{WORKER_TLS, init_auto_lane};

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

#[inline]
pub fn set_current_worker_lane(lane: usize) {
    WORKER_TLS.with(|tls| {
        tls.lane.set(lane);
        tls.lane_set.set(true);
    });
}

#[inline(always)]
pub fn current_worker_lane() -> usize {
    WORKER_TLS.with(|tls| {
        if tls.lane_set.get() {
            tls.lane.get()
        } else {
            init_auto_lane(tls)
        }
    })
}

pub const TOTAL_PIPELINE_SLOTS: usize = PipeKind::COUNT;

const _: () = assert!(!std::mem::needs_drop::<PipelineSlot>());
const _: () = assert!(PAGE_SIZE.is_multiple_of(std::mem::align_of::<PipelineSlot>()));

type CoreSlotRow = [PipelineSlot; TOTAL_PIPELINE_SLOTS];

pub struct MetricsStore {
    _region: ContiguousRegion,
    slots_ptr: NonNull<CoreSlotRow>,
    cores: usize,
    global: GlobalMetrics,
    pool: PoolMetrics,
}

// SAFETY: `slots_ptr` points into `_region` containing exclusively atomic `PipelineSlot` counters.
unsafe impl Send for MetricsStore {}
// SAFETY: All `PipelineSlot` counters are mutated exclusively through atomic operations.
unsafe impl Sync for MetricsStore {}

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
        let total_bytes = cores * std::mem::size_of::<CoreSlotRow>();
        let num_pages = total_bytes.div_ceil(PAGE_SIZE);
        let owner = register_global_owner("metrics_store");
        let mut region = alloc_contiguous_or_dedicated(owner, num_pages);
        region.as_mut_slice()[..total_bytes].fill(0);
        let slots_ptr = NonNull::new(region.as_mut_ptr() as *mut CoreSlotRow)
            .expect("MetricsStore ContiguousRegion returned null");

        Self {
            _region: region,
            slots_ptr,
            cores,
            global: GlobalMetrics::new(),
            pool: PoolMetrics::new(),
        }
    }

    #[inline(always)]
    fn core_slots(&self) -> &[CoreSlotRow] {
        // SAFETY: `slots_ptr` owns `self.cores` zero-initialized `CoreSlotRow` entries inside `_region`.
        unsafe { std::slice::from_raw_parts(self.slots_ptr.as_ptr(), self.cores) }
    }

    #[inline(always)]
    pub fn active_cores(&self) -> usize {
        self.cores
    }

    #[inline(always)]
    pub const fn slot_index(pipe: PipeKind) -> usize {
        pipe as usize
    }

    #[inline(always)]
    pub const fn decode_slot_index(index: usize) -> Option<PipeKind> {
        PipeKind::from_u8(index as u8)
    }

    #[inline(always)]
    pub fn slot_on_core(&self, core_id: usize, pipe: PipeKind) -> &PipelineSlot {
        let core_idx = core_id % self.cores;
        let idx = pipe as usize;
        // SAFETY: `self.cores >= 1` so `core_idx < self.cores`, and `idx < PipeKind::COUNT == TOTAL_PIPELINE_SLOTS`.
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
        let mut status_totals = [[0u64; InternalStatus::COUNT]; TOTAL_PIPELINE_SLOTS];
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

        MetricsSnapshot {
            captured_at_nanos: velda_core::clock::now_unix_nanos(),
            pipelines,
            global,
            pool: self.pool.snapshot(),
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
