pub mod domain;
pub mod post_sync;
pub mod pre_sync;
pub mod sync;

use serde::{Deserialize, Serialize};

pub use post_sync::{IpcNotifier, SyncNotification, notify_cycle_completed, send_notification};
pub use pre_sync::{ControlPlaneProvider, LocalFileProvider, PreSyncStage, Provider};
pub use sync::{SyncComposition, SyncOutcome, validate_streaming_policy};

pub use domain::etp::{DomainHeader as EtpDomainHeader, EtpFile, EtpSyncConfig};
pub use domain::listener::{
    DomainHeader as ListenerDomainHeader, ListenerApplicationConfig, ListenerConfig,
    ListenerTlsConfig, ListenerTransportConfig, ListenersFile,
};
pub use domain::plugin::*;
pub use domain::route::{
    DomainHeader as RouteDomainHeader, RouteConfig, RouteMatch, RoutePhasePlugins, RouteTimeouts,
    RoutesFile,
};
pub use domain::tls::{DomainHeader as TlsDomainHeader, TlsConfig, TlsFile};
pub use domain::upstream::{
    ActiveHealthConfig, DnsTarget, DomainHeader as UpstreamDomainHeader, EndpointConfig,
    HealthCheckConfig, LoadBalancerConfig, PassiveHealthConfig, ResolverConfig, UpstreamConfig,
    UpstreamPoolConfig, UpstreamProtocolConfig, UpstreamTimeouts, UpstreamTlsConfig, UpstreamsFile,
};
pub use velda_core::StreamingMode;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON format error in {domain}: {reason}")]
    InvalidJson { domain: String, reason: String },

    #[error("Validation error in {domain}: {reason}")]
    Validation { domain: String, reason: String },

    #[error("Compilation error in {domain}: {reason}")]
    Compile { domain: String, reason: String },

    #[error("Manifest error: {0}")]
    Manifest(String),

    #[error("Notification error: {0}")]
    Notify(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestConfig {
    pub schema_version: u32,
    pub revision: u64,
    pub configuration: ManifestFiles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFiles {
    pub files: Vec<ManifestFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFileEntry {
    pub name: String,
    pub path: String,
    pub required: bool,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub hash: Option<String>,
}
