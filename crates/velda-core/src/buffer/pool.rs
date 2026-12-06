use std::sync::Arc;

use super::slab::{AdaptiveSlabLimits, PayloadSlabPool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptivePoolConfig {
    pub small_slabs: usize,
    pub small_max_cap: usize,
    pub medium_slabs: usize,
    pub medium_max_cap: usize,
    pub standard_slabs: usize,
    pub standard_max_cap: usize,
    pub large_slabs: usize,
    pub large_max_cap: usize,
    pub idle_ttl_secs: u64,
}

impl AdaptivePoolConfig {
    #[inline(always)]
    pub fn slab_limits(&self) -> AdaptiveSlabLimits {
        AdaptiveSlabLimits {
            small_baseline: self.small_slabs,
            small_max_cap: self.small_max_cap,
            medium_baseline: self.medium_slabs,
            medium_max_cap: self.medium_max_cap,
            standard_baseline: self.standard_slabs,
            standard_max_cap: self.standard_max_cap,
            large_baseline: self.large_slabs,
            large_max_cap: self.large_max_cap,
            idle_ttl_secs: self.idle_ttl_secs,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CoreBufferPool {
    pub core_id: usize,
    pub slabs: Arc<PayloadSlabPool>,
}

impl CoreBufferPool {
    pub fn new(
        core_id: usize,
        small_slabs: usize,
        medium_slabs: usize,
        standard_slabs: usize,
        large_slabs: usize,
    ) -> Self {
        Self {
            core_id,
            slabs: PayloadSlabPool::new(small_slabs, medium_slabs, standard_slabs, large_slabs),
        }
    }

    pub fn with_adaptive_limits(core_id: usize, config: AdaptivePoolConfig) -> Self {
        Self {
            core_id,
            slabs: PayloadSlabPool::with_adaptive_limits(config.slab_limits()),
        }
    }

    #[inline(always)]
    pub fn maintain(&self) -> (usize, usize) {
        self.slabs.maintain()
    }

    #[inline(always)]
    pub fn sweep_expired(&self) -> usize {
        self.slabs.sweep_expired()
    }
}

#[derive(Clone, Debug)]
pub struct ShardedBufferPool {
    pools: Arc<[CoreBufferPool]>,
}

impl Default for ShardedBufferPool {
    fn default() -> Self {
        Self::new(1, 16, 16, 16, 16)
    }
}

impl ShardedBufferPool {
    pub fn new(
        num_cores: usize,
        small_slabs: usize,
        medium_slabs: usize,
        standard_slabs: usize,
        large_slabs: usize,
    ) -> Self {
        let count = num_cores.max(1);
        let pools = (0..count)
            .map(|id| {
                CoreBufferPool::new(id, small_slabs, medium_slabs, standard_slabs, large_slabs)
            })
            .collect::<Vec<_>>()
            .into();
        Self { pools }
    }

    pub fn with_adaptive_limits(num_cores: usize, config: AdaptivePoolConfig) -> Self {
        let count = num_cores.max(1);
        let pools = (0..count)
            .map(|id| CoreBufferPool::with_adaptive_limits(id, config))
            .collect::<Vec<_>>()
            .into();
        Self { pools }
    }

    #[inline(always)]
    pub fn core_pool(&self, core_id: usize) -> &CoreBufferPool {
        &self.pools[core_id % self.pools.len()]
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.pools.len()
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.pools.is_empty()
    }

    #[inline(always)]
    pub fn maintain_lane(&self, lane_id: usize) -> (usize, usize) {
        self.core_pool(lane_id).maintain()
    }

    pub fn sweep_all_cores(&self) -> usize {
        self.pools.iter().map(CoreBufferPool::sweep_expired).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::slab::SlabClass;

    #[test]
    fn sharded_distribution() {
        let sharded = ShardedBufferPool::new(4, 4, 4, 4, 4);
        assert_eq!(sharded.len(), 4);
        assert!(!sharded.is_empty());

        let pool_0 = sharded.core_pool(0);
        assert_eq!(pool_0.core_id, 0);
        assert_eq!(sharded.core_pool(1).core_id, 1);
        assert_eq!(sharded.core_pool(4).core_id, 0);

        let s_lease = pool_0.slabs.acquire(SlabClass::Medium16K).unwrap();
        assert_eq!(s_lease.len(), 16384);

        let std_lease = pool_0.slabs.acquire(SlabClass::Standard32K).unwrap();
        assert_eq!(std_lease.len(), 32768);
    }

    #[test]
    fn sweep_all_cores() {
        crate::clock::init_clock();
        let config = AdaptivePoolConfig {
            small_slabs: 2,
            small_max_cap: 4,
            medium_slabs: 2,
            medium_max_cap: 4,
            standard_slabs: 2,
            standard_max_cap: 4,
            large_slabs: 2,
            large_max_cap: 4,
            idle_ttl_secs: 15,
        };
        let sharded = ShardedBufferPool::with_adaptive_limits(2, config);

        let pool_0 = sharded.core_pool(0);
        let s1 = pool_0.slabs.acquire(SlabClass::Small4K).unwrap();
        let s2 = pool_0.slabs.acquire(SlabClass::Small4K).unwrap();
        let s3 = pool_0.slabs.acquire(SlabClass::Small4K).unwrap();
        drop((s1, s2, s3));

        assert_eq!(sharded.sweep_all_cores(), 0);
        assert_eq!(pool_0.slabs.total_pooled(SlabClass::Small4K), 3);
    }

    #[test]
    fn maintain_lane_isolation() {
        let config = AdaptivePoolConfig {
            small_slabs: 4,
            small_max_cap: 8,
            medium_slabs: 4,
            medium_max_cap: 8,
            standard_slabs: 4,
            standard_max_cap: 8,
            large_slabs: 4,
            large_max_cap: 8,
            idle_ttl_secs: 15,
        };
        let sharded = ShardedBufferPool::with_adaptive_limits(2, config);

        let pool_0 = sharded.core_pool(0);
        let leases: Vec<_> = (0..4)
            .map(|_| pool_0.slabs.acquire(SlabClass::Standard32K).unwrap())
            .collect();

        let s_stats = sharded.maintain_lane(0);
        assert!(s_stats.1 > 0);

        let pool_1 = sharded.core_pool(1);
        assert_eq!(pool_1.slabs.active_leases(SlabClass::Standard32K), 0);
        assert_eq!(pool_1.slabs.total_pooled(SlabClass::Standard32K), 4);

        drop(leases);
    }
}
