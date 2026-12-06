#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveBufferDimensions {
    pub small_baseline: usize,
    pub small_max_cap: usize,
    pub medium_baseline: usize,
    pub medium_max_cap: usize,
    pub standard_baseline: usize,
    pub standard_max_cap: usize,
    pub large_baseline: usize,
    pub large_max_cap: usize,
}

impl AdaptiveBufferDimensions {
    #[inline]
    pub fn buffer_pool_dimensions_per_core(max_idle: usize) -> (usize, usize, usize, usize) {
        let small_slabs = max_idle.clamp(128, 1024);
        let medium_slabs = (max_idle / 2).clamp(64, 512);
        let standard_slabs = (max_idle / 4).clamp(32, 256);
        let large_slabs = (max_idle / 8).clamp(16, 128);
        (small_slabs, medium_slabs, standard_slabs, large_slabs)
    }

    #[inline]
    pub fn adaptive_burst_cap(
        baseline: usize,
        total_memory_bytes: usize,
        num_cores: usize,
        item_bytes: usize,
    ) -> usize {
        let triple_baseline = baseline.saturating_mul(3);
        let headroom_20_pct = (total_memory_bytes as f64 * 0.20) as usize;
        let per_core_headroom = headroom_20_pct / num_cores.max(1);
        let max_from_headroom = baseline.saturating_add(per_core_headroom / item_bytes.max(1));
        triple_baseline.min(max_from_headroom).max(baseline)
    }

    #[inline]
    pub fn from_hardware(max_idle: usize, total_memory_bytes: usize, num_cores: usize) -> Self {
        let (small_baseline, medium_baseline, standard_baseline, large_baseline) =
            Self::buffer_pool_dimensions_per_core(max_idle);

        Self {
            small_baseline,
            small_max_cap: Self::adaptive_burst_cap(
                small_baseline,
                total_memory_bytes,
                num_cores,
                4096,
            ),
            medium_baseline,
            medium_max_cap: Self::adaptive_burst_cap(
                medium_baseline,
                total_memory_bytes,
                num_cores,
                16384,
            ),
            standard_baseline,
            standard_max_cap: Self::adaptive_burst_cap(
                standard_baseline,
                total_memory_bytes,
                num_cores,
                32768,
            ),
            large_baseline,
            large_max_cap: Self::adaptive_burst_cap(
                large_baseline,
                total_memory_bytes,
                num_cores,
                65536,
            ),
        }
    }

    #[inline]
    pub fn for_topology(topo: &crate::hardware::HardwareTopology) -> Self {
        Self::from_hardware(
            topo.optimal_max_idle_per_key,
            topo.memory_bytes,
            topo.available_cores,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_burst_cap() {
        let cap = AdaptiveBufferDimensions::adaptive_burst_cap(100, 1024 * 1024 * 1024, 4, 16384);
        assert_eq!(cap, 300);

        let cap_constrained =
            AdaptiveBufferDimensions::adaptive_burst_cap(50, 10 * 1024 * 1024, 4, 65536);
        assert_eq!(cap_constrained, 58);
    }
}
