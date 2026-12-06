use std::time::Duration;

pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(3600);
pub const MAX_CONNS_PER_BUCKET: usize = 64;
pub const MAX_STREAMS_PER_CONN: u32 = 64;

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
        Self {
            max_idle_per_key: MAX_CONNS_PER_BUCKET,
            max_concurrent_streams: MAX_STREAMS_PER_CONN,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            max_lifetime: Some(DEFAULT_MAX_LIFETIME),
        }
    }
}

impl PoolConfig {
    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> (Self, usize) {
        let config = Self {
            max_idle_per_key: topo.optimal_max_idle_per_key.min(MAX_CONNS_PER_BUCKET),
            max_concurrent_streams: MAX_STREAMS_PER_CONN,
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
pub fn optimal_max_concurrent_streams(_cores: usize, _ram_bytes: usize) -> u32 {
    MAX_STREAMS_PER_CONN
}

#[inline]
pub(crate) fn optimal_max_idle_per_key(_workers: usize) -> usize {
    MAX_CONNS_PER_BUCKET
}

#[inline]
pub fn probed_max_idle_per_key() -> usize {
    MAX_CONNS_PER_BUCKET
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

#[inline]
pub(crate) fn duration_to_ms_sat(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[inline]
pub(crate) fn safe_idle_cutoff_ms(idle_timeout: Duration) -> u64 {
    // QUIRK: evaluate 3/4 in u128 before narrowing so huge Durations saturate cleanly instead of wrapping or clamping to 25%.
    u64::try_from(idle_timeout.as_millis().saturating_mul(3) / 4).unwrap_or(u64::MAX)
}

impl PoolStats {
    #[inline]
    pub fn hit_ratio(&self) -> f64 {
        let total = self.hits.saturating_add(self.misses);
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
        assert_eq!(cfg.max_idle_per_key, MAX_CONNS_PER_BUCKET);
        assert_eq!(cfg.max_concurrent_streams, MAX_STREAMS_PER_CONN);

        let topo_16 = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            16,
            4 * 1024 * 1024 * 1024,
        );
        let (cfg, shards) = PoolConfig::for_topology(&topo_16);
        assert_eq!(shards, 32);
        assert_eq!(cfg.max_idle_per_key, MAX_CONNS_PER_BUCKET);
        assert_eq!(cfg.max_concurrent_streams, MAX_STREAMS_PER_CONN);

        let topo_64 = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            64,
            64 * 1024 * 1024 * 1024,
        );
        let (cfg, shards) = PoolConfig::for_topology(&topo_64);
        assert_eq!(shards, 128);
        assert_eq!(cfg.max_idle_per_key, MAX_CONNS_PER_BUCKET);
        assert_eq!(cfg.max_concurrent_streams, MAX_STREAMS_PER_CONN);
    }

    #[test]
    fn cutoff_overflow() {
        assert_eq!(duration_to_ms_sat(Duration::MAX), u64::MAX);
        assert_eq!(safe_idle_cutoff_ms(Duration::MAX), u64::MAX);

        let wrap_trigger = Duration::from_secs(u64::MAX / 500);
        assert_eq!(duration_to_ms_sat(wrap_trigger), u64::MAX);
        assert_eq!(safe_idle_cutoff_ms(wrap_trigger), u64::MAX);

        let near_u64_max = Duration::from_millis(u64::MAX);
        assert_eq!(
            safe_idle_cutoff_ms(near_u64_max),
            ((u64::MAX as u128 * 3) / 4) as u64
        );
        assert_eq!(safe_idle_cutoff_ms(Duration::from_millis(100)), 75);
        assert!(safe_idle_cutoff_ms(near_u64_max) <= duration_to_ms_sat(near_u64_max));
    }
}
