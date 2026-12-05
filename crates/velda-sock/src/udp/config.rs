#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpSocketConfig {
    pub recv_buffer_size: Option<usize>,
    pub send_buffer_size: Option<usize>,
    pub reuseport: bool,
    pub concurrency_shards: usize,
    pub freebind: bool,
    pub gro: bool,
    pub rxq_ovfl: bool,
    pub prefer_busy_poll: bool,
    pub gso: bool,
}

impl Default for UdpSocketConfig {
    fn default() -> Self {
        Self {
            recv_buffer_size: None,
            send_buffer_size: None,
            reuseport: cfg!(unix),
            concurrency_shards: 1,
            freebind: false,
            gro: false,
            rxq_ovfl: false,
            prefer_busy_poll: false,
            gso: false,
        }
    }
}

impl UdpSocketConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_recv_buffer_size(mut self, size: usize) -> Self {
        self.recv_buffer_size = Some(size);
        self
    }

    pub fn with_send_buffer_size(mut self, size: usize) -> Self {
        self.send_buffer_size = Some(size);
        self
    }

    pub fn with_freebind(mut self, freebind: bool) -> Self {
        self.freebind = freebind;
        self
    }

    pub fn with_gro(mut self, gro: bool) -> Self {
        self.gro = gro;
        self
    }

    pub fn with_rxq_ovfl(mut self, rxq_ovfl: bool) -> Self {
        self.rxq_ovfl = rxq_ovfl;
        self
    }

    pub fn with_prefer_busy_poll(mut self, enabled: bool) -> Self {
        self.prefer_busy_poll = enabled;
        self
    }

    pub fn with_gso(mut self, enabled: bool) -> Self {
        self.gso = enabled;
        self
    }

    pub fn with_reuseport(mut self, reuseport: bool) -> Self {
        self.reuseport = reuseport;
        self
    }

    pub fn with_concurrency_shards(mut self, shards: usize) -> Self {
        self.concurrency_shards = shards.max(1);
        self
    }

    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        let ram_gb = topo.memory_bytes / (1024 * 1024 * 1024);
        let udp_buf = (ram_gb * 2 * 1024 * 1024).clamp(1024 * 1024, 32 * 1024 * 1024);
        let mut cfg = Self {
            recv_buffer_size: Some(udp_buf),
            send_buffer_size: Some(udp_buf),
            concurrency_shards: topo.available_cores().max(1),
            ..Self::default()
        };
        if topo.kernel.supports_udp_gro() {
            cfg.gro = true;
            cfg.rxq_ovfl = true;
        } else if topo.kernel.supports_so_rxq_ovfl() {
            cfg.rxq_ovfl = true;
        }
        if topo.kernel.supports_udp_segment() {
            cfg.gso = true;
        }
        if topo.kernel.supports_so_prefer_busy_poll() {
            cfg.prefer_busy_poll = true;
        }
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::hardware::{HardwareTopology, KernelProfile, KernelVersion};

    #[test]
    fn builder() {
        let cfg = UdpSocketConfig::new()
            .with_recv_buffer_size(65536)
            .with_send_buffer_size(32768)
            .with_freebind(true)
            .with_gro(true)
            .with_rxq_ovfl(true)
            .with_gso(true)
            .with_prefer_busy_poll(true);

        assert_eq!(cfg.recv_buffer_size, Some(65536));
        assert_eq!(cfg.send_buffer_size, Some(32768));
        assert!(cfg.freebind);
        assert!(cfg.gro);
        assert!(cfg.rxq_ovfl);
        assert!(cfg.gso);
        assert!(cfg.prefer_busy_poll);
    }

    #[test]
    fn for_topology() {
        let topo = HardwareTopology::with_workers_and_memory(4, 4 * 1024 * 1024 * 1024);
        let cfg = UdpSocketConfig::for_topology(&topo);
        assert_eq!(cfg.concurrency_shards, 4);
        assert!(cfg.recv_buffer_size.is_some());

        let topo_5_11 = HardwareTopology::with_workers_and_memory(16, 16 * 1024 * 1024 * 1024)
            .with_kernel(KernelProfile::new(KernelVersion::new(5, 11, 0)));
        let cfg_5_11 = UdpSocketConfig::for_topology(&topo_5_11);
        assert!(cfg_5_11.gso);
        assert!(cfg_5_11.prefer_busy_poll);
    }
}
