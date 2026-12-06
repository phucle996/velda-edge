use std::time::Duration;

pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(3600);

const MIN_SHARDS: usize = 8;
const MAX_SHARDS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolConfig {
    pub max_idle_per_key: usize,
    pub max_concurrent_streams: u32,
    pub idle_timeout: Duration,
    pub max_lifetime: Option<Duration>,
}

impl Default for PoolConfig {
    fn default() -> Self {
        let hw = velda_core::hardware::global_hardware_topology();
        Self {
            max_idle_per_key: hw.optimal_max_idle_per_key,
            max_concurrent_streams: ((hw.available_cores.max(1) * 64) as u32).clamp(128, 1024),
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            max_lifetime: Some(DEFAULT_MAX_LIFETIME),
        }
    }
}

impl PoolConfig {
    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> (Self, usize) {
        let config = Self {
            max_idle_per_key: topo.optimal_max_idle_per_key,
            max_concurrent_streams: ((topo.available_cores.max(1) * 64) as u32).clamp(128, 1024),
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            max_lifetime: Some(DEFAULT_MAX_LIFETIME),
        };
        (config, topo.concurrency_shards)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PoolStats {
    pub hits: u64,
    pub misses: u64,
    pub releases: u64,
    pub evictions: u64,
}

#[inline]
pub fn optimal_max_concurrent_streams(cores: usize, _ram_bytes: usize) -> u32 {
    ((cores.max(1) * 32) as u32).clamp(64, 256)
}

#[inline]
pub(crate) fn optimal_max_idle_per_key(workers: usize) -> usize {
    let hw = velda_core::hardware::global_hardware_topology();
    velda_core::hardware::compute_optimal_pool_concurrency(workers, hw.memory_bytes).0
}

#[inline]
pub fn probed_max_idle_per_key() -> usize {
    velda_core::hardware::global_hardware_topology().optimal_max_idle_per_key
}

#[inline]
pub(crate) fn optimal_shard_count(workers: usize) -> usize {
    let target = (workers.max(1) * 2).next_power_of_two();
    target.clamp(MIN_SHARDS, MAX_SHARDS)
}

#[inline]
pub(crate) fn probed_shard_count() -> usize {
    velda_core::hardware::global_hardware_topology().concurrency_shards
}

impl PoolStats {
    #[inline]
    pub fn hit_ratio(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_for_topology() {
        let topo_2 =
            velda_core::hardware::HardwareTopology::with_workers_and_memory(2, 512 * 1024 * 1024);
        let (cfg, shards) = PoolConfig::for_topology(&topo_2);
        assert_eq!(shards, 8);
        assert_eq!(cfg.max_idle_per_key, 256);
        assert_eq!(cfg.max_concurrent_streams, 128);

        let topo_16 = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            16,
            4 * 1024 * 1024 * 1024,
        );
        let (cfg, shards) = PoolConfig::for_topology(&topo_16);
        assert_eq!(shards, 32);
        assert_eq!(cfg.max_idle_per_key, 256);
        assert_eq!(cfg.max_concurrent_streams, 1024);

        let topo_64 = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            64,
            64 * 1024 * 1024 * 1024,
        );
        let (cfg, shards) = PoolConfig::for_topology(&topo_64);
        assert_eq!(shards, 128);
        assert_eq!(cfg.max_idle_per_key, 256);
        assert_eq!(cfg.max_concurrent_streams, 1024);
    }
}
