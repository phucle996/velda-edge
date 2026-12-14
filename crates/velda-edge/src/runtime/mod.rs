pub mod ai;
pub mod container;
pub mod etp_router;
mod ingress;
pub mod lut;
pub mod pipeline;
pub mod plugin;
pub mod router;
pub mod tls;

pub use container::{ContainerTable, ContainerWorker, build_container_table};
pub use lut::{build_runtime_luts, prepare_runtime_luts};
pub use pipeline::{PipelineTable, TcpPipeline, TcpProtocol, UdpPipeline, UdpProtocol};
pub use plugin::{PluginTable, build_plugin_table};
pub use router::build_router;
pub use tls::{compile_tls_client, compile_tls_server};

use crate::upstream::UpstreamTable;

use std::sync::Arc;

use arc_swap::ArcSwap;
use velda_core::hardware::OverloadTracker;
use velda_ingress::IngressBinding;
use velda_router::Router;
use velda_sock::{TcpListenerConfig, UdpSocketConfig};
use velda_sync::domain::ai::AiGatewaySyncConfig;
use velda_sync::domain::container::ContainerSyncConfig;
use velda_sync::domain::etp::EtpSyncConfig;
use velda_sync::domain::listener::ListenerConfig;
use velda_sync::domain::plugin::PluginConfig;
use velda_sync::domain::route::RouteConfig;
use velda_sync::domain::tls::TlsConfig;
use velda_sync::domain::upstream::UpstreamConfig;
use velda_tls::{TlsClientEngine, TlsServerEngine};

use crate::error::EdgeError;

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfig {
    pub listeners: Vec<ListenerConfig>,
    pub routes: Vec<RouteConfig>,
    pub upstreams: Vec<UpstreamConfig>,
    pub containers: Vec<ContainerSyncConfig>,
    pub ai: AiGatewaySyncConfig,
    pub plugins: Vec<PluginConfig>,
    pub tls: Vec<TlsConfig>,
    pub etps: Vec<EtpSyncConfig>,
}

impl RuntimeConfig {
    pub fn active_bindings(&self) -> Result<Vec<IngressBinding>, EdgeError> {
        self.active_bindings_with_configs(None, None)
    }

    pub fn active_bindings_with_configs(
        &self,
        tcp_config: Option<&TcpListenerConfig>,
        udp_config: Option<&UdpSocketConfig>,
    ) -> Result<Vec<IngressBinding>, EdgeError> {
        ingress::active_bindings_with_configs(&self.listeners, tcp_config, udp_config)
    }
}

#[derive(Debug, Clone)]
pub struct Runtime {
    pub revision: u64,
    pub config: RuntimeConfig,
    pub router: Router,
    pub pipelines: PipelineTable,
    pub upstreams: UpstreamTable,
    pub containers: Arc<ContainerTable>,
    pub route_to_upstream: Box<[u16]>,
    pub tls_server: Option<TlsServerEngine>,
    pub tls_client: Option<TlsClientEngine>,
    pub plugins: Arc<PluginTable>,
    pub overload: Arc<OverloadTracker>,
    pub memory_arena: Arc<velda_core::memory::MemoryArena>,
    pub io_owner: velda_core::memory::OwnerId,
    pub etp_table: Arc<velda_etp::EtpRegistry>,
    pub etp_router: Arc<etp_router::EtpRouter>,
    pub ai: Arc<ai::AiGatewayRuntime>,
}

impl Default for Runtime {
    fn default() -> Self {
        let memory_arena = Arc::clone(velda_core::memory::global_memory_arena());
        let io_owner = memory_arena.register_owner("io_body");
        Self {
            revision: 0,
            config: RuntimeConfig::default(),
            router: Router::default(),
            pipelines: PipelineTable::default(),
            upstreams: UpstreamTable::default(),
            containers: Arc::default(),
            route_to_upstream: Box::default(),
            tls_server: None,
            tls_client: None,
            plugins: Arc::default(),
            overload: Arc::default(),
            memory_arena,
            io_owner,
            etp_table: Arc::default(),
            etp_router: Arc::default(),
            ai: Arc::default(),
        }
    }
}

pub type SharedRuntime = Arc<ArcSwap<Runtime>>;

impl Runtime {
    pub fn empty() -> Self {
        Self::default()
    }
}

pub fn new_shared_runtime(initial: Runtime) -> SharedRuntime {
    Arc::new(ArcSwap::from_pointee(initial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_runtime_swap() {
        let empty = Runtime::empty();
        assert_eq!(empty.revision, 0);
        assert!(empty.config.listeners.is_empty());
        assert!(empty.route_to_upstream.is_empty());

        let shared = new_shared_runtime(Runtime {
            revision: 1,
            ..Default::default()
        });
        assert_eq!(shared.load().revision, 1);

        shared.store(Arc::new(Runtime {
            revision: 2,
            ..Default::default()
        }));
        assert_eq!(shared.load().revision, 2);
    }
}
