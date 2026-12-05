use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use velda_core::InternalStatus;

use super::counter::PIPELINE_COUNTERS_LEN;
use super::types::StreamCompletion;

const _: () = assert!(InternalStatus::COUNT <= 64);

pub(crate) const IDX_BYTES_RX: usize = 0;
pub(crate) const IDX_BYTES_TX: usize = 1;
pub(crate) const IDX_DUR_1MS: usize = 2;
pub(crate) const IDX_DUR_5MS: usize = 3;
pub(crate) const IDX_DUR_10MS: usize = 4;
pub(crate) const IDX_DUR_50MS: usize = 5;
pub(crate) const IDX_DUR_250MS: usize = 6;
pub(crate) const IDX_DUR_1000MS: usize = 7;
pub(crate) const IDX_DUR_INF: usize = 8;
pub(crate) const IDX_TTFB_1MS: usize = 9;
pub(crate) const IDX_TTFB_5MS: usize = 10;
pub(crate) const IDX_TTFB_10MS: usize = 11;
pub(crate) const IDX_TTFB_50MS: usize = 12;
pub(crate) const IDX_TTFB_250MS: usize = 13;
pub(crate) const IDX_TTFB_INF: usize = 14;

#[repr(align(64))]
pub struct PipelineSlot {
    pub(crate) status_mask: AtomicU64,
    pub(crate) active_streams: AtomicI64,
    pub(crate) status_counts: [AtomicU64; InternalStatus::COUNT],
    pub(crate) counters: [AtomicU64; PIPELINE_COUNTERS_LEN],
}

impl Default for PipelineSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl PipelineSlot {
    pub const fn new() -> Self {
        Self {
            status_mask: AtomicU64::new(0),
            active_streams: AtomicI64::new(0),
            status_counts: [const { AtomicU64::new(0) }; InternalStatus::COUNT],
            counters: [const { AtomicU64::new(0) }; PIPELINE_COUNTERS_LEN],
        }
    }

    #[inline(always)]
    pub fn stream_started(&self) {
        self.active_streams.fetch_add(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn stream_ended(&self) {
        self.active_streams.fetch_sub(1, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn record_completion(&self, completion: &StreamCompletion) {
        let idx = completion.internal_status as usize;
        self.status_counts[idx].fetch_add(1, Ordering::Relaxed);
        let bit = 1u64 << idx;
        if (self.status_mask.load(Ordering::Relaxed) & bit) == 0 {
            self.status_mask.fetch_or(bit, Ordering::Relaxed);
        }

        if completion.bytes_rx > 0 {
            self.counters[IDX_BYTES_RX].fetch_add(completion.bytes_rx, Ordering::Relaxed);
        }
        if completion.bytes_tx > 0 {
            self.counters[IDX_BYTES_TX].fetch_add(completion.bytes_tx, Ordering::Relaxed);
        }

        let dur_idx = if completion.duration_ns <= 1_000_000 {
            IDX_DUR_1MS
        } else if completion.duration_ns <= 5_000_000 {
            IDX_DUR_5MS
        } else if completion.duration_ns <= 10_000_000 {
            IDX_DUR_10MS
        } else if completion.duration_ns <= 50_000_000 {
            IDX_DUR_50MS
        } else if completion.duration_ns <= 250_000_000 {
            IDX_DUR_250MS
        } else if completion.duration_ns <= 1_000_000_000 {
            IDX_DUR_1000MS
        } else {
            IDX_DUR_INF
        };
        self.counters[dur_idx].fetch_add(1, Ordering::Relaxed);

        if completion.ttfb_ns > 0 {
            let ttfb_idx = if completion.ttfb_ns <= 1_000_000 {
                IDX_TTFB_1MS
            } else if completion.ttfb_ns <= 5_000_000 {
                IDX_TTFB_5MS
            } else if completion.ttfb_ns <= 10_000_000 {
                IDX_TTFB_10MS
            } else if completion.ttfb_ns <= 50_000_000 {
                IDX_TTFB_50MS
            } else if completion.ttfb_ns <= 250_000_000 {
                IDX_TTFB_250MS
            } else {
                IDX_TTFB_INF
            };
            self.counters[ttfb_idx].fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub fn accumulate_status_counts(&self, mut mask: u64, dst: &mut [u64; InternalStatus::COUNT]) {
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if idx < InternalStatus::COUNT {
                dst[idx] = dst[idx].saturating_add(self.status_counts[idx].load(Ordering::Relaxed));
            }
        }
    }

    #[inline(always)]
    pub fn load_counters(&self, dst: &mut [u64; PIPELINE_COUNTERS_LEN]) {
        let mut i = 0;
        while i < PIPELINE_COUNTERS_LEN {
            dst[i] = self.counters[i].load(Ordering::Relaxed);
            dst[i + 1] = self.counters[i + 1].load(Ordering::Relaxed);
            dst[i + 2] = self.counters[i + 2].load(Ordering::Relaxed);
            dst[i + 3] = self.counters[i + 3].load(Ordering::Relaxed);
            i += 4;
        }
    }
}
