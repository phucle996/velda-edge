use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

pub const TTFT_MS_BOUNDS: [u64; 11] = [
    50, 100, 200, 350, 500, 750, 1_000, 2_000, 5_000, 10_000, 30_000,
];
pub const TPOT_MS_BOUNDS: [u64; 9] = [5, 10, 20, 35, 50, 75, 100, 200, 500];
const MAX_AI_METRIC_SHARDS: usize = 128;

#[repr(C, align(64))]
struct AiMetricsSlot {
    requests_total: AtomicU64,
    requests_ok: AtomicU64,
    active_inflight: AtomicI64,
    input_tokens_total: AtomicU64,
    output_tokens_total: AtomicU64,
    ttft_sum_ms: AtomicU64,
    ttft_count: AtomicU64,
    tpot_sum_ms: AtomicU64,
    tpot_count: AtomicU64,
    ttft_buckets: [AtomicU64; 12],
    tpot_buckets: [AtomicU64; 10],
    requests_4xx: AtomicU64,
    requests_5xx: AtomicU64,
    quota_rejected_total: AtomicU64,
    quota_store_fail_closed_total: AtomicU64,
    model_unavailable_total: AtomicU64,
    missing_usage_total: AtomicU64,
    guardrail_blocked_total: AtomicU64,
    guardrail_redacted_total: AtomicU64,
    guardrail_output_blocked_total: AtomicU64,
    cache_hit_exact_total: AtomicU64,
    cache_hit_semantic_total: AtomicU64,
    cache_tokens_saved_total: AtomicU64,
}

impl AiMetricsSlot {
    const fn new() -> Self {
        Self {
            requests_total: AtomicU64::new(0),
            requests_ok: AtomicU64::new(0),
            active_inflight: AtomicI64::new(0),
            input_tokens_total: AtomicU64::new(0),
            output_tokens_total: AtomicU64::new(0),
            ttft_sum_ms: AtomicU64::new(0),
            ttft_count: AtomicU64::new(0),
            tpot_sum_ms: AtomicU64::new(0),
            tpot_count: AtomicU64::new(0),
            ttft_buckets: [const { AtomicU64::new(0) }; 12],
            tpot_buckets: [const { AtomicU64::new(0) }; 10],
            requests_4xx: AtomicU64::new(0),
            requests_5xx: AtomicU64::new(0),
            quota_rejected_total: AtomicU64::new(0),
            quota_store_fail_closed_total: AtomicU64::new(0),
            model_unavailable_total: AtomicU64::new(0),
            missing_usage_total: AtomicU64::new(0),
            guardrail_blocked_total: AtomicU64::new(0),
            guardrail_redacted_total: AtomicU64::new(0),
            guardrail_output_blocked_total: AtomicU64::new(0),
            cache_hit_exact_total: AtomicU64::new(0),
            cache_hit_semantic_total: AtomicU64::new(0),
            cache_tokens_saved_total: AtomicU64::new(0),
        }
    }
}

#[repr(C, align(64))]
pub struct AiMetrics {
    slots: Box<[AiMetricsSlot]>,
    mask: usize,
}

const _: () = {
    assert!(std::mem::align_of::<AiMetricsSlot>() == 64);
    assert!(std::mem::size_of::<AiMetricsSlot>() == 384);
    assert!(!std::mem::needs_drop::<AiMetricsSlot>());
    assert!(std::mem::align_of::<AiMetrics>() == 64);
    assert!(std::mem::size_of::<AiMetrics>() == 64);
};

#[derive(Debug, Clone, Copy, Default)]
pub struct AiMetricsSnapshot {
    pub requests_total: u64,
    pub requests_ok: u64,
    pub requests_4xx: u64,
    pub requests_5xx: u64,
    pub quota_rejected_total: u64,
    pub quota_store_fail_closed_total: u64,
    pub model_unavailable_total: u64,
    pub missing_usage_total: u64,
    pub guardrail_blocked_total: u64,
    pub guardrail_redacted_total: u64,
    pub guardrail_output_blocked_total: u64,
    pub cache_hit_exact_total: u64,
    pub cache_hit_semantic_total: u64,
    pub cache_tokens_saved_total: u64,
    pub input_tokens_total: u64,
    pub output_tokens_total: u64,
    pub active_inflight: i64,
    pub ttft_buckets: [u64; 12],
    pub ttft_sum_ms: u64,
    pub ttft_count: u64,
    pub tpot_buckets: [u64; 10],
    pub tpot_sum_ms: u64,
    pub tpot_count: u64,
}

impl AiMetrics {
    pub fn new() -> Self {
        let cores = velda_core::hardware::global_hardware_topology()
            .available_cores
            .max(1);
        Self::with_shards(cores)
    }

    pub fn with_shards(cores: usize) -> Self {
        let count = cores.clamp(1, MAX_AI_METRIC_SHARDS).next_power_of_two();
        let mut slots = Vec::with_capacity(count);
        for _ in 0..count {
            slots.push(AiMetricsSlot::new());
        }
        Self {
            slots: slots.into_boxed_slice(),
            mask: count - 1,
        }
    }

    #[inline(always)]
    fn slot(&self) -> &AiMetricsSlot {
        let lane = velda_core::worker::current_core_lane() & self.mask;
        &self.slots[lane]
    }

    #[inline(always)]
    pub fn record_request(&self, status: u16) {
        let s = self.slot();
        s.requests_total.fetch_add(1, Ordering::Relaxed);
        if status < 400 {
            s.requests_ok.fetch_add(1, Ordering::Relaxed);
        } else if status < 500 {
            s.requests_4xx.fetch_add(1, Ordering::Relaxed);
        } else {
            s.requests_5xx.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn inc_quota_rejected(&self) {
        self.slot()
            .quota_rejected_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_quota_store_fail_closed(&self) {
        self.slot()
            .quota_store_fail_closed_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_model_unavailable(&self) {
        self.slot()
            .model_unavailable_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_missing_usage(&self) {
        self.slot()
            .missing_usage_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_guardrail_blocked(&self) {
        self.slot()
            .guardrail_blocked_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_guardrail_redacted(&self) {
        self.slot()
            .guardrail_redacted_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_guardrail_output_blocked(&self) {
        self.slot()
            .guardrail_output_blocked_total
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_cache_hit(&self, is_semantic: bool, tokens_saved: u64) {
        let s = self.slot();
        if is_semantic {
            s.cache_hit_semantic_total.fetch_add(1, Ordering::Relaxed);
        } else {
            s.cache_hit_exact_total.fetch_add(1, Ordering::Relaxed);
        }
        if tokens_saved > 0 {
            s.cache_tokens_saved_total
                .fetch_add(tokens_saved, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn add_tokens(&self, input_tokens: u64, output_tokens: u64) {
        let s = self.slot();
        if input_tokens > 0 {
            s.input_tokens_total
                .fetch_add(input_tokens, Ordering::Relaxed);
        }
        if output_tokens > 0 {
            s.output_tokens_total
                .fetch_add(output_tokens, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn inc_inflight(&self) {
        self.slot().active_inflight.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn dec_inflight(&self) {
        self.slot().active_inflight.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn observe_ttft_ms(&self, ms: u64) {
        let s = self.slot();
        s.ttft_sum_ms.fetch_add(ms, Ordering::Relaxed);
        s.ttft_count.fetch_add(1, Ordering::Relaxed);
        let mut idx = TTFT_MS_BOUNDS.len();
        let mut i = 0;
        while i < TTFT_MS_BOUNDS.len() {
            if ms <= TTFT_MS_BOUNDS[i] {
                idx = i;
                break;
            }
            i += 1;
        }
        s.ttft_buckets[idx].fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn observe_tpot_ms(&self, ms: u64) {
        let s = self.slot();
        s.tpot_sum_ms.fetch_add(ms, Ordering::Relaxed);
        s.tpot_count.fetch_add(1, Ordering::Relaxed);
        let mut idx = TPOT_MS_BOUNDS.len();
        let mut i = 0;
        while i < TPOT_MS_BOUNDS.len() {
            if ms <= TPOT_MS_BOUNDS[i] {
                idx = i;
                break;
            }
            i += 1;
        }
        s.tpot_buckets[idx].fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> AiMetricsSnapshot {
        let mut out = AiMetricsSnapshot::default();
        for s in &self.slots {
            out.requests_total = out
                .requests_total
                .wrapping_add(s.requests_total.load(Ordering::Relaxed));
            out.requests_ok = out
                .requests_ok
                .wrapping_add(s.requests_ok.load(Ordering::Relaxed));
            out.requests_4xx = out
                .requests_4xx
                .wrapping_add(s.requests_4xx.load(Ordering::Relaxed));
            out.requests_5xx = out
                .requests_5xx
                .wrapping_add(s.requests_5xx.load(Ordering::Relaxed));
            out.quota_rejected_total = out
                .quota_rejected_total
                .wrapping_add(s.quota_rejected_total.load(Ordering::Relaxed));
            out.quota_store_fail_closed_total = out
                .quota_store_fail_closed_total
                .wrapping_add(s.quota_store_fail_closed_total.load(Ordering::Relaxed));
            out.model_unavailable_total = out
                .model_unavailable_total
                .wrapping_add(s.model_unavailable_total.load(Ordering::Relaxed));
            out.missing_usage_total = out
                .missing_usage_total
                .wrapping_add(s.missing_usage_total.load(Ordering::Relaxed));
            out.guardrail_blocked_total = out
                .guardrail_blocked_total
                .wrapping_add(s.guardrail_blocked_total.load(Ordering::Relaxed));
            out.guardrail_redacted_total = out
                .guardrail_redacted_total
                .wrapping_add(s.guardrail_redacted_total.load(Ordering::Relaxed));
            out.guardrail_output_blocked_total = out
                .guardrail_output_blocked_total
                .wrapping_add(s.guardrail_output_blocked_total.load(Ordering::Relaxed));
            out.cache_hit_exact_total = out
                .cache_hit_exact_total
                .wrapping_add(s.cache_hit_exact_total.load(Ordering::Relaxed));
            out.cache_hit_semantic_total = out
                .cache_hit_semantic_total
                .wrapping_add(s.cache_hit_semantic_total.load(Ordering::Relaxed));
            out.cache_tokens_saved_total = out
                .cache_tokens_saved_total
                .wrapping_add(s.cache_tokens_saved_total.load(Ordering::Relaxed));
            out.input_tokens_total = out
                .input_tokens_total
                .wrapping_add(s.input_tokens_total.load(Ordering::Relaxed));
            out.output_tokens_total = out
                .output_tokens_total
                .wrapping_add(s.output_tokens_total.load(Ordering::Relaxed));
            out.active_inflight = out
                .active_inflight
                .wrapping_add(s.active_inflight.load(Ordering::Relaxed));
            out.ttft_sum_ms = out
                .ttft_sum_ms
                .wrapping_add(s.ttft_sum_ms.load(Ordering::Relaxed));
            out.ttft_count = out
                .ttft_count
                .wrapping_add(s.ttft_count.load(Ordering::Relaxed));
            out.tpot_sum_ms = out
                .tpot_sum_ms
                .wrapping_add(s.tpot_sum_ms.load(Ordering::Relaxed));
            out.tpot_count = out
                .tpot_count
                .wrapping_add(s.tpot_count.load(Ordering::Relaxed));
            for (dst, src) in out.ttft_buckets.iter_mut().zip(s.ttft_buckets.iter()) {
                *dst = dst.wrapping_add(src.load(Ordering::Relaxed));
            }
            for (dst, src) in out.tpot_buckets.iter_mut().zip(s.tpot_buckets.iter()) {
                *dst = dst.wrapping_add(src.load(Ordering::Relaxed));
            }
        }
        out
    }
}

impl Default for AiMetrics {
    fn default() -> Self {
        Self::new()
    }
}

static GLOBAL_AI_METRICS: OnceLock<AiMetrics> = OnceLock::new();

#[inline(always)]
pub fn global_ai_metrics() -> &'static AiMetrics {
    GLOBAL_AI_METRICS.get_or_init(AiMetrics::new)
}
