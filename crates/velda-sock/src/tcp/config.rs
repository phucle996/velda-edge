use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpListenerConfig {
    pub nodelay: bool,
    pub keepalive: Option<Duration>,
    pub backlog: u32,
    pub recv_buffer_size: Option<usize>,
    pub send_buffer_size: Option<usize>,
    pub copy_buffer_size: usize,
    pub reuseport: bool,
    pub concurrency_shards: usize,
    pub quickack: bool,
    pub defer_accept_secs: Option<u32>,
    pub fastopen_backlog: Option<u32>,
    pub busy_poll_us: Option<u32>,
    pub incoming_cpu: bool,
    pub notsent_lowat: Option<u32>,
    pub user_timeout: Option<Duration>,
    pub freebind: bool,
    pub prefer_busy_poll: bool,
    pub rto_min_us: Option<u32>,
    pub delack_max_us: Option<u32>,
    pub bbr: bool,
}

impl Default for TcpListenerConfig {
    fn default() -> Self {
        Self {
            nodelay: true,
            keepalive: Some(Duration::from_secs(60)),
            backlog: 1024,
            recv_buffer_size: None,
            send_buffer_size: None,
            copy_buffer_size: 16 * 1024,
            reuseport: cfg!(unix),
            concurrency_shards: 1,
            quickack: false,
            defer_accept_secs: None,
            fastopen_backlog: None,
            busy_poll_us: None,
            incoming_cpu: false,
            notsent_lowat: None,
            user_timeout: None,
            freebind: false,
            prefer_busy_poll: false,
            rto_min_us: None,
            delack_max_us: None,
            bbr: false,
        }
    }
}

impl TcpListenerConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_nodelay(mut self, nodelay: bool) -> Self {
        self.nodelay = nodelay;
        self
    }

    pub fn with_copy_buffer_size(mut self, size: usize) -> Self {
        self.copy_buffer_size = size;
        self
    }

    pub fn with_backlog(mut self, backlog: u32) -> Self {
        self.backlog = backlog;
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

    pub fn with_quickack(mut self, quickack: bool) -> Self {
        self.quickack = quickack;
        self
    }

    pub fn with_defer_accept(mut self, secs: Option<u32>) -> Self {
        self.defer_accept_secs = secs;
        self
    }

    pub fn with_fastopen_backlog(mut self, backlog: Option<u32>) -> Self {
        self.fastopen_backlog = backlog;
        self
    }

    pub fn with_busy_poll(mut self, busy_poll_us: Option<u32>) -> Self {
        self.busy_poll_us = busy_poll_us;
        self
    }

    pub fn with_incoming_cpu(mut self, enabled: bool) -> Self {
        self.incoming_cpu = enabled;
        self
    }

    pub fn with_keepalive(mut self, keepalive: Option<Duration>) -> Self {
        self.keepalive = keepalive;
        self
    }

    pub fn with_recv_buffer_size(mut self, size: usize) -> Self {
        self.recv_buffer_size = Some(size);
        self
    }

    pub fn with_send_buffer_size(mut self, size: usize) -> Self {
        self.send_buffer_size = Some(size);
        self
    }

    pub fn with_notsent_lowat(mut self, lowat: Option<u32>) -> Self {
        self.notsent_lowat = lowat;
        self
    }

    pub fn with_user_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.user_timeout = timeout;
        self
    }

    pub fn with_freebind(mut self, freebind: bool) -> Self {
        self.freebind = freebind;
        self
    }

    pub fn with_prefer_busy_poll(mut self, enabled: bool) -> Self {
        self.prefer_busy_poll = enabled;
        self
    }

    pub fn with_rto_min_us(mut self, us: Option<u32>) -> Self {
        self.rto_min_us = us;
        self
    }

    pub fn with_delack_max_us(mut self, us: Option<u32>) -> Self {
        self.delack_max_us = us;
        self
    }

    pub fn with_bbr(mut self, bbr: bool) -> Self {
        self.bbr = bbr;
        self
    }

    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        let mut cfg = Self {
            backlog: ((topo.available_cores * 1024).clamp(1024, 32768)) as u32,
            copy_buffer_size: (topo.available_cores * 8 * 1024).clamp(16 * 1024, 64 * 1024),
            concurrency_shards: topo.available_cores().max(1),
            ..Self::default()
        };

        if topo.kernel.supports_tcp_fastopen_server() {
            cfg.fastopen_backlog = Some((cfg.backlog / 4).max(256));
        }
        if topo.kernel.supports_defer_accept() {
            cfg.defer_accept_secs = Some(1);
        }
        if topo.kernel.supports_busy_poll() && topo.available_cores >= 2 {
            cfg.busy_poll_us = Some(50);
        }
        if topo.kernel.supports_incoming_cpu() {
            cfg.incoming_cpu = true;
        }
        if topo.kernel.supports_tcp_notsent_lowat() {
            let ram_gb = topo.memory_bytes / (1024 * 1024 * 1024);
            cfg.notsent_lowat = Some(((ram_gb * 16 * 1024).clamp(16 * 1024, 128 * 1024)) as u32);
        }
        if topo.kernel.supports_tcp_user_timeout() {
            cfg.user_timeout = Some(Duration::from_secs(30));
        }
        if topo.kernel.supports_tcp_microsecond_rto() {
            cfg.rto_min_us = Some(5_000);
            cfg.delack_max_us = Some(2_000);
        }
        if topo.kernel.supports_so_prefer_busy_poll() {
            cfg.prefer_busy_poll = true;
        }
        if topo.kernel.supports_bbr() {
            cfg.bbr = true;
        }
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::hardware::{HardwareTopology, KernelProfile, KernelVersion};

    #[test]
    fn defaults_and_builder() {
        let def = TcpListenerConfig::default();
        assert!(def.nodelay);
        assert_eq!(def.backlog, 1024);
        assert_eq!(def.keepalive, Some(Duration::from_secs(60)));

        let cfg = TcpListenerConfig::new()
            .with_nodelay(false)
            .with_backlog(2048)
            .with_keepalive(None)
            .with_recv_buffer_size(65536)
            .with_send_buffer_size(32768)
            .with_incoming_cpu(true)
            .with_notsent_lowat(Some(32768))
            .with_user_timeout(Some(Duration::from_secs(45)))
            .with_freebind(true)
            .with_prefer_busy_poll(true)
            .with_rto_min_us(Some(3_000))
            .with_delack_max_us(Some(1_500));

        assert!(!cfg.nodelay);
        assert_eq!(cfg.backlog, 2048);
        assert_eq!(cfg.keepalive, None);
        assert_eq!(cfg.recv_buffer_size, Some(65536));
        assert_eq!(cfg.send_buffer_size, Some(32768));
        assert!(cfg.incoming_cpu);
        assert_eq!(cfg.notsent_lowat, Some(32768));
        assert_eq!(cfg.user_timeout, Some(Duration::from_secs(45)));
        assert!(cfg.freebind);
        assert!(cfg.prefer_busy_poll);
        assert_eq!(cfg.rto_min_us, Some(3_000));
        assert_eq!(cfg.delack_max_us, Some(1_500));
    }

    #[test]
    fn for_topology() {
        let topo = HardwareTopology::with_workers_and_memory(4, 8 * 1024 * 1024 * 1024);
        let cfg = TcpListenerConfig::for_topology(&topo);
        assert_eq!(cfg.concurrency_shards, 4);
        assert_eq!(cfg.copy_buffer_size, 32 * 1024);
        assert_eq!(cfg.backlog, 4096);

        let topo_6_9 = HardwareTopology::with_workers_and_memory(16, 16 * 1024 * 1024 * 1024)
            .with_kernel(KernelProfile::new(KernelVersion::new(6, 9, 0)));
        let cfg_6_9 = TcpListenerConfig::for_topology(&topo_6_9);
        assert!(cfg_6_9.prefer_busy_poll);
        assert_eq!(cfg_6_9.defer_accept_secs, Some(1));
        assert_eq!(cfg_6_9.rto_min_us, Some(5_000));
        assert_eq!(cfg_6_9.delack_max_us, Some(2_000));
    }
}
