mod ingress;
pub mod lut;
pub mod pipeline;
pub mod plugin;
pub mod router;
pub mod tls;

pub use lut::build_runtime_luts;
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
use velda_sync::post_sync::etp::EtpSyncConfig;
use velda_sync::post_sync::listener::ListenerConfig;
use velda_sync::post_sync::plugin::PluginConfig;
use velda_sync::post_sync::route::RouteConfig;
use velda_sync::post_sync::tls::TlsConfig;
use velda_sync::post_sync::upstream::UpstreamConfig;
use velda_tls::{TlsClientEngine, TlsServerEngine};

use crate::error::EdgeError;

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfig {
    pub listeners: Vec<ListenerConfig>,
    pub routes: Vec<RouteConfig>,
    pub upstreams: Vec<UpstreamConfig>,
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

#[derive(Debug, Clone, Default)]
pub struct Runtime {
    pub revision: u64,
    pub config: RuntimeConfig,
    pub router: Router,
    pub pipelines: PipelineTable,
    pub upstreams: UpstreamTable,
    pub route_to_upstream: Box<[u16]>,
    pub tls_server: Option<TlsServerEngine>,
    pub tls_client: Option<TlsClientEngine>,
    pub plugins: Arc<PluginTable>,
    pub overload: Arc<OverloadTracker>,
    pub buffer_pool: Arc<velda_core::buffer::pool::ShardedBufferPool>,
    pub etp_table: Arc<velda_etp::EtpRegistry>,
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
    fn empty_runtime() {
        let rt = Runtime::empty();
        assert_eq!(rt.revision, 0);
        assert_eq!(rt.config.listeners.len(), 0);
        assert_eq!(rt.config.routes.len(), 0);
        assert_eq!(rt.route_to_upstream.len(), 0);
    }

    #[test]
    fn atomic_swap() {
        let initial = Runtime {
            revision: 1,
            ..Default::default()
        };
        let shared = new_shared_runtime(initial);
        assert_eq!(shared.load().revision, 1);

        let updated = Runtime {
            revision: 2,
            ..Default::default()
        };
        shared.store(Arc::new(updated));
        assert_eq!(shared.load().revision, 2);
    }
}
