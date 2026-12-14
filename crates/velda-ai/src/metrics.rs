use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

pub const TTFT_MS_BOUNDS: [u64; 11] = [
    50, 100, 200, 350, 500, 750, 1_000, 2_000, 5_000, 10_000, 30_000,
];
pub const TPOT_MS_BOUNDS: [u64; 9] = [5, 10, 20, 35, 50, 75, 100, 200, 500];

#[repr(C, align(64))]
struct AlignedU64(AtomicU64);

#[repr(C, align(64))]
struct AlignedI64(AtomicI64);

pub struct AiMetrics {
    requests_total: AlignedU64,
    requests_ok: AlignedU64,
    requests_4xx: AlignedU64,
    requests_5xx: AlignedU64,
    quota_rejected_total: AlignedU64,
    quota_store_fail_closed_total: AlignedU64,
    model_unavailable_total: AlignedU64,
    missing_usage_total: AlignedU64,
    input_tokens_total: AlignedU64,
    output_tokens_total: AlignedU64,
    active_inflight: AlignedI64,
    ttft_buckets: [AtomicU64; 12],
    ttft_sum_ms: AtomicU64,
    ttft_count: AtomicU64,
    tpot_buckets: [AtomicU64; 10],
    tpot_sum_ms: AtomicU64,
    tpot_count: AtomicU64,
}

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
    pub const fn new() -> Self {
        Self {
            requests_total: AlignedU64(AtomicU64::new(0)),
            requests_ok: AlignedU64(AtomicU64::new(0)),
            requests_4xx: AlignedU64(AtomicU64::new(0)),
            requests_5xx: AlignedU64(AtomicU64::new(0)),
            quota_rejected_total: AlignedU64(AtomicU64::new(0)),
            quota_store_fail_closed_total: AlignedU64(AtomicU64::new(0)),
            model_unavailable_total: AlignedU64(AtomicU64::new(0)),
            missing_usage_total: AlignedU64(AtomicU64::new(0)),
            input_tokens_total: AlignedU64(AtomicU64::new(0)),
            output_tokens_total: AlignedU64(AtomicU64::new(0)),
            active_inflight: AlignedI64(AtomicI64::new(0)),
            ttft_buckets: [const { AtomicU64::new(0) }; 12],
            ttft_sum_ms: AtomicU64::new(0),
            ttft_count: AtomicU64::new(0),
            tpot_buckets: [const { AtomicU64::new(0) }; 10],
            tpot_sum_ms: AtomicU64::new(0),
            tpot_count: AtomicU64::new(0),
        }
    }

    #[inline(always)]
    pub fn record_request(&self, status: u16) {
        self.requests_total.0.fetch_add(1, Ordering::Relaxed);
        if status < 400 {
            self.requests_ok.0.fetch_add(1, Ordering::Relaxed);
        } else if status < 500 {
            self.requests_4xx.0.fetch_add(1, Ordering::Relaxed);
        } else {
            self.requests_5xx.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn inc_quota_rejected(&self) {
        self.quota_rejected_total.0.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_quota_store_fail_closed(&self) {
        self.quota_store_fail_closed_total
            .0
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_model_unavailable(&self) {
        self.model_unavailable_total
            .0
            .fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn inc_missing_usage(&self) {
        self.missing_usage_total.0.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn add_tokens(&self, input_tokens: u64, output_tokens: u64) {
        if input_tokens > 0 {
            self.input_tokens_total
                .0
                .fetch_add(input_tokens, Ordering::Relaxed);
        }
        if output_tokens > 0 {
            self.output_tokens_total
                .0
                .fetch_add(output_tokens, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn inc_inflight(&self) {
        self.active_inflight.0.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn dec_inflight(&self) {
        self.active_inflight.0.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn observe_ttft_ms(&self, ms: u64) {
        self.ttft_sum_ms.fetch_add(ms, Ordering::Relaxed);
        self.ttft_count.fetch_add(1, Ordering::Relaxed);
        let mut idx = TTFT_MS_BOUNDS.len();
        let mut i = 0;
        while i < TTFT_MS_BOUNDS.len() {
            if ms <= TTFT_MS_BOUNDS[i] {
                idx = i;
                break;
            }
            i += 1;
        }
        self.ttft_buckets[idx].fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn observe_tpot_ms(&self, ms: u64) {
        self.tpot_sum_ms.fetch_add(ms, Ordering::Relaxed);
        self.tpot_count.fetch_add(1, Ordering::Relaxed);
        let mut idx = TPOT_MS_BOUNDS.len();
        let mut i = 0;
        while i < TPOT_MS_BOUNDS.len() {
            if ms <= TPOT_MS_BOUNDS[i] {
                idx = i;
                break;
            }
            i += 1;
        }
        self.tpot_buckets[idx].fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> AiMetricsSnapshot {
        let mut ttft_buckets = [0u64; 12];
        for (dst, src) in ttft_buckets.iter_mut().zip(self.ttft_buckets.iter()) {
            *dst = src.load(Ordering::Relaxed);
        }
        let mut tpot_buckets = [0u64; 10];
        for (dst, src) in tpot_buckets.iter_mut().zip(self.tpot_buckets.iter()) {
            *dst = src.load(Ordering::Relaxed);
        }
        AiMetricsSnapshot {
            requests_total: self.requests_total.0.load(Ordering::Relaxed),
            requests_ok: self.requests_ok.0.load(Ordering::Relaxed),
            requests_4xx: self.requests_4xx.0.load(Ordering::Relaxed),
            requests_5xx: self.requests_5xx.0.load(Ordering::Relaxed),
            quota_rejected_total: self.quota_rejected_total.0.load(Ordering::Relaxed),
            quota_store_fail_closed_total: self
                .quota_store_fail_closed_total
                .0
                .load(Ordering::Relaxed),
            model_unavailable_total: self.model_unavailable_total.0.load(Ordering::Relaxed),
            missing_usage_total: self.missing_usage_total.0.load(Ordering::Relaxed),
            input_tokens_total: self.input_tokens_total.0.load(Ordering::Relaxed),
            output_tokens_total: self.output_tokens_total.0.load(Ordering::Relaxed),
            active_inflight: self.active_inflight.0.load(Ordering::Relaxed),
            ttft_buckets,
            ttft_sum_ms: self.ttft_sum_ms.load(Ordering::Relaxed),
            ttft_count: self.ttft_count.load(Ordering::Relaxed),
            tpot_buckets,
            tpot_sum_ms: self.tpot_sum_ms.load(Ordering::Relaxed),
            tpot_count: self.tpot_count.load(Ordering::Relaxed),
        }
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
