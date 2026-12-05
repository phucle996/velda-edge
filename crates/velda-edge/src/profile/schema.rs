use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct HardwareProfile {
    pub detected_ram_bytes: usize,
    pub detected_cores: usize,
    pub worker_threads: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveryRuntimeConfig {
    pub max_dns_cache_capacity: usize,
    pub max_lkg_capacity: usize,
    #[serde(default = "default_max_negative_ttl_secs")]
    pub max_negative_ttl_secs: u64,
    pub query_timeout_ms: u64,
    pub negative_ttl_secs: u64,
    pub positive_ttl_secs: u64,
}

pub(crate) const fn default_max_negative_ttl_secs() -> u64 {
    60
}

pub(crate) const fn default_reuseport() -> bool {
    cfg!(unix)
}

pub(crate) const fn default_concurrency_shards() -> usize {
    1
}

pub(crate) const fn default_true() -> bool {
    true
}

pub(crate) const fn default_session_shards() -> usize {
    16
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TcpRuntimeConfig {
    pub backlog: u32,
    pub nodelay: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepalive_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recv_buffer_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_buffer_size: Option<usize>,
    pub copy_buffer_size: usize,
    #[serde(default = "default_reuseport")]
    pub reuseport: bool,
    #[serde(default = "default_concurrency_shards")]
    pub concurrency_shards: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quickack: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defer_accept_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fastopen_backlog: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_poll_us: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incoming_cpu: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notsent_lowat: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freebind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbr: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UdpRuntimeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recv_buffer_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_buffer_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuseport: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency_shards: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freebind: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gro: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gso: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rxq_ovfl: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefer_busy_poll: Option<bool>,
}

impl UdpRuntimeConfig {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.recv_buffer_size.is_none()
            && self.send_buffer_size.is_none()
            && self.reuseport.is_none()
            && self.concurrency_shards.is_none()
            && self.freebind.is_none()
            && self.gro.is_none()
            && self.gso.is_none()
            && self.rxq_ovfl.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransportRuntimeConfig {
    #[serde(skip)]
    pub io_workers: usize,
    pub max_active_connections: usize,
    pub reconcile_channel_capacity: usize,
    #[serde(default = "default_true")]
    pub cpu_pinning: bool,
    pub tcp: TcpRuntimeConfig,
    #[serde(default, skip_serializing_if = "UdpRuntimeConfig::is_empty")]
    pub udp: UdpRuntimeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TlsRuntimeConfig {
    pub session_cache_capacity: usize,
    #[serde(default = "default_session_shards")]
    pub session_shards: usize,
    pub max_early_data_size: u32,
    pub send_tls13_tickets: usize,
    pub handshake_timeout_secs: u64,
}

impl TlsRuntimeConfig {
    pub fn to_tls_server_params(&self) -> velda_tls::TlsServerParams {
        velda_tls::TlsServerParams {
            session_cache_capacity: self.session_cache_capacity,
            session_shards: self.session_shards,
            max_early_data_size: self.max_early_data_size,
            send_tls13_tickets: self.send_tls13_tickets,
            handshake_timeout: std::time::Duration::from_secs(self.handshake_timeout_secs),
        }
    }
}
