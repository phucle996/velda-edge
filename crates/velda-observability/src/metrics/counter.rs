use velda_core::InternalStatus;

pub const PIPELINE_COUNTERS_LEN: usize = 16;

#[inline]
pub(crate) fn add_pipeline_counters(
    dst: &mut [u64; PIPELINE_COUNTERS_LEN],
    src: &[u64; PIPELINE_COUNTERS_LEN],
) {
    for i in 0..PIPELINE_COUNTERS_LEN {
        dst[i] = dst[i].saturating_add(src[i]);
    }
}

#[inline]
pub(crate) fn add_status_counts(
    dst: &mut [u64; InternalStatus::COUNT],
    src: &[u64; InternalStatus::COUNT],
    mut mask: u64,
) {
    while mask != 0 {
        let idx = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if idx < InternalStatus::COUNT {
            dst[idx] = dst[idx].saturating_add(src[idx]);
        }
    }
}

#[inline]
pub fn add_counters(dst: &mut [u64], src: &[u64]) {
    let len = dst.len().min(src.len());
    if let (Some(dst_arr), Some(src_arr)) = (
        dst.first_chunk_mut::<PIPELINE_COUNTERS_LEN>(),
        src.first_chunk::<PIPELINE_COUNTERS_LEN>(),
    ) {
        add_pipeline_counters(dst_arr, src_arr);
        for i in PIPELINE_COUNTERS_LEN..len {
            dst[i] = dst[i].saturating_add(src[i]);
        }
    } else {
        for i in 0..len {
            dst[i] = dst[i].saturating_add(src[i]);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineMetricsTotals {
    pub status_mask: u64,
    pub status_counts: [u64; InternalStatus::COUNT],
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

impl Default for PipelineMetricsTotals {
    fn default() -> Self {
        Self {
            status_mask: 0,
            status_counts: [0; InternalStatus::COUNT],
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
        }
    }
}

impl PipelineMetricsTotals {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_pipeline_counters_saturating() {
        let mut base_dst = [0u64; PIPELINE_COUNTERS_LEN];
        let mut src = [0u64; PIPELINE_COUNTERS_LEN];
        for i in 0..PIPELINE_COUNTERS_LEN {
            base_dst[i] = (i as u64 + 1) * 1_000_000;
            src[i] = (i as u64 + 1) * 2_500_000;
        }

        let mut dst = base_dst;
        add_pipeline_counters(&mut dst, &src);

        for i in 0..PIPELINE_COUNTERS_LEN {
            assert_eq!(dst[i], base_dst[i].saturating_add(src[i]));
        }
    }

    #[test]
    fn status_bitmask_totals() {
        let mut a = [0u64; InternalStatus::COUNT];
        let mut b = [0u64; InternalStatus::COUNT];
        a[InternalStatus::Completed as usize] = 100;
        a[InternalStatus::ClientCanceled as usize] = 20;
        b[InternalStatus::RouteNotFound as usize] = 5;
        b[InternalStatus::UpstreamStale as usize] = 2;

        let mut totals = PipelineMetricsTotals::default();
        let mask_a = (1u64 << InternalStatus::Completed as u64)
            | (1u64 << InternalStatus::ClientCanceled as u64);
        let mask_b = (1u64 << InternalStatus::RouteNotFound as u64)
            | (1u64 << InternalStatus::UpstreamStale as u64);

        add_status_counts(&mut totals.status_counts, &a, mask_a);
        add_status_counts(&mut totals.status_counts, &b, mask_b);
        totals.status_mask = mask_a | mask_b;

        assert_eq!(totals.count(InternalStatus::Completed), 100);
        assert_eq!(totals.count(InternalStatus::ClientCanceled), 20);
        assert_eq!(totals.count(InternalStatus::RouteNotFound), 5);
        assert_eq!(totals.count(InternalStatus::UpstreamStale), 2);
        assert_eq!(totals.total_requests(), 127);
    }
}
