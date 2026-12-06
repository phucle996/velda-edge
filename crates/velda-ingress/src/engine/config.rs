use velda_sock::{TcpListenerConfig, UdpSocketConfig};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    pub io_workers: usize,
    pub max_active_connections: usize,
    pub reconcile_channel_capacity: usize,
    pub tcp: TcpListenerConfig,
    pub udp: UdpSocketConfig,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            io_workers: 2,
            max_active_connections: 50_000,
            reconcile_channel_capacity: 64,
            tcp: TcpListenerConfig::default(),
            udp: UdpSocketConfig::default(),
        }
    }
}

impl EngineConfig {
    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        let exact_cores = topo.available_cores().max(1);
        let reconcile_channel_capacity = (exact_cores * 32).clamp(64, 4096);
        Self {
            io_workers: exact_cores,
            max_active_connections: (topo.memory_bytes / 32768).clamp(10_000, 2_000_000),
            reconcile_channel_capacity,
            tcp: TcpListenerConfig::for_topology(topo),
            udp: UdpSocketConfig::for_topology(topo),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::hardware::HardwareTopology;

    #[test]
    fn for_topology_cores() {
        for (cores, mem) in [
            (1, 512 * 1024 * 1024),
            (3, 4 * 1024 * 1024 * 1024),
            (6, 16 * 1024 * 1024 * 1024),
        ] {
            let topo = HardwareTopology::with_workers_and_memory(cores, mem);
            let cfg = EngineConfig::for_topology(&topo);
            assert_eq!(cfg.io_workers, cores);
            assert_eq!(cfg.tcp.concurrency_shards, cores);
            assert_eq!(cfg.udp.concurrency_shards, cores);
        }
    }
}
