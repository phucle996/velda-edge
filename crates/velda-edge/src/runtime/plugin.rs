//! In-memory Route Plugin Plan Table (`runtime::plugin`).
//!
//! ```text
//!   PluginConfig[]
//!        │
//!        ▼
//!   instantiate_plugin() + wire_plugin_etps()
//!        │
//!        ├──► route.plugins       ─► RoutePluginPlan (O(1) hot-path dispatch per route_id)
//!        └──► background_plugins  ─► reconcile_plugin_tasks (velda-plugin schedules by u8 task_weight)
//! ```
//!
//! Pre-compiles declarative [`PluginConfig`] definitions into typed [`LoadedPlugin`] instances
//! and builds O(1) lock-free [`RoutePluginPlan`] lookup tables for request hot paths.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use velda_core::{ProtocolFamily, StreamingMode};
use velda_plugin::{
    LoadedPlugin, RoutePluginPlan, build_route_plugin_plan, instantiate_plugin, wire_plugin_etps,
};
use velda_sync::post_sync::listener::ListenerConfig;
use velda_sync::post_sync::plugin::PluginConfig;
use velda_sync::post_sync::route::RouteConfig;
use velda_sync::post_sync::upstream::UpstreamConfig;

use crate::error::EdgeError;

/// Active in-memory plugin table holding pre-compiled [`RoutePluginPlan`] execution plans.
#[derive(Clone, Default)]
pub struct PluginTable {
    /// O(1) integer lookup table: u16 -> RoutePluginPlan.
    pub routes: FxHashMap<u16, Arc<RoutePluginPlan>>,
    /// Active plugins across all phases with non-zero `task_weight` (`> 0`).
    pub background_plugins: Vec<LoadedPlugin>,
    /// Canonical empty plan singleton used for routes without any declared plugins.
    pub empty_plan: Arc<RoutePluginPlan>,
}

impl std::fmt::Debug for PluginTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginTable")
            .field("routes_count", &self.routes.len())
            .field("background_plugins_count", &self.background_plugins.len())
            .finish()
    }
}

impl PluginTable {
    /// Creates a new empty plugin table.
    pub fn empty() -> Self {
        Self {
            routes: FxHashMap::default(),
            background_plugins: Vec::new(),
            empty_plan: Arc::new(RoutePluginPlan::default()),
        }
    }

    /// Returns the pre-compiled plugin execution plan for the given route identifier.
    ///
    /// If the route has no plugins or route_id is unknown, returns the canonical empty plan.
    #[inline(always)]
    pub fn get_plan(&self, route_id: u16) -> &Arc<RoutePluginPlan> {
        self.routes.get(&route_id).unwrap_or(&self.empty_plan)
    }

    /// Returns `true` if the route has at least one active plugin hook.
    #[inline(always)]
    pub fn has_plugins(&self, route_id: u16) -> bool {
        self.routes.get(&route_id).is_some_and(|p| !p.is_empty())
    }
}

/// Pre-compiles all plugin instances and constructs the static [`PluginTable`].
pub fn build_plugin_table(
    plugins: &[PluginConfig],
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    listeners: &[ListenerConfig],
    etp_registry: &velda_etp::EtpRegistry,
) -> Result<PluginTable, EdgeError> {
    let upstream_ids: Vec<&str> = upstreams.iter().map(|u| u.id.as_str()).collect();
    let mut available_plugins = FxHashMap::default();
    let mut background_plugins = Vec::new();
    for plugin_cfg in plugins {
        let loaded = instantiate_plugin(plugin_cfg, &upstream_ids).map_err(|e| {
            EdgeError::InvalidConfig {
                detail: format!("Failed to instantiate plugin '{}': {e}", plugin_cfg.id),
            }
        })?;
        let weight = loaded.task_weight();
        if weight > 100 {
            return Err(EdgeError::InvalidConfig {
                detail: format!(
                    "Plugin '{}' declared invalid task_weight ({weight}); valid range is 0..=100",
                    plugin_cfg.id,
                ),
            });
        }
        if weight > 0 {
            background_plugins.push(loaded.clone());
        }
        available_plugins.insert(plugin_cfg.id.clone(), loaded);
    }

    // Wire External Third-Party (velda-etp) pool instances into ETP-backed plugins
    wire_plugin_etps(&available_plugins, etp_registry).map_err(|e| EdgeError::InvalidConfig {
        detail: format!("Failed to wire plugin ETPs: {e}"),
    })?;

    // Host Ingress Port Authority: register Traffic Ingress listeners with SocketManager
    let socket_manager = velda_sock::socket::global_socket_manager();
    for l in listeners {
        if let Ok(addr) = l.address.parse::<std::net::SocketAddr>() {
            let (ip, port_be) = velda_sock::socket_addr_to_raw(addr);
            let proto = match l.transport.protocol.to_ascii_lowercase().as_str() {
                "udp" => velda_sock::socket::SocketProtocol::Udp,
                _ => velda_sock::socket::SocketProtocol::Tcp,
            };
            socket_manager
                .register_traffic_socket(ip, port_be, proto, &l.id)
                .map_err(|e| EdgeError::InvalidConfig {
                    detail: format!("Ingress listener port conflict: {e}"),
                })?;
        }
    }

    let listener_map: FxHashMap<&str, &ListenerConfig> =
        listeners.iter().map(|l| (l.id.as_str(), l)).collect();

    let mut route_plans = FxHashMap::default();
    let empty_plan = Arc::new(RoutePluginPlan::default());

    for (idx, route) in routes.iter().enumerate() {
        if route.plugins.is_empty() {
            continue;
        }

        let listener = listener_map.get(route.listener.as_str()).copied();
        let (protocol_family, streaming_mode) = if let Some(l) = listener {
            let family =
                ProtocolFamily::parse(&l.application.protocol).unwrap_or(ProtocolFamily::Http);
            let streaming = l.application.streaming;
            (family, streaming)
        } else {
            (ProtocolFamily::Http, StreamingMode::DISABLED)
        };

        let plan = build_route_plugin_plan(
            &route.id,
            &route.plugins,
            &available_plugins,
            protocol_family,
            streaming_mode,
        )
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Failed to build plugin plan for route '{}': {e}", route.id),
        })?;

        if !plan.is_empty() {
            let route_id = idx as u16;
            route_plans.insert(route_id, Arc::new(plan));
        }
    }

    Ok(PluginTable {
        routes: route_plans,
        background_plugins,
        empty_plan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_plugin_table() {
        let table = PluginTable::empty();
        let non_existent = 999;
        assert!(!table.has_plugins(non_existent));
        assert!(table.get_plan(non_existent).is_empty());
        assert!(table.background_plugins.is_empty());
    }

    #[test]
    fn test_build_plugin_table_retains_weighted_background_plugins() {
        let probe_sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let probe_addr = probe_sock.local_addr().unwrap();
        drop(probe_sock);

        let plugins = vec![PluginConfig {
            id: "health_probe".into(),
            config: serde_json::json!({
                "listen": probe_addr.to_string(),
                "liveness_path": "/livez",
                "readiness_path": "/readyz",
                "check_interval_ms": 1000,
                "timeout_ms": 500
            }),
        }];
        let table = build_plugin_table(&plugins, &[], &[], &[], &velda_etp::EtpRegistry::default())
            .expect("build_plugin_table");

        assert_eq!(table.background_plugins.len(), 1);
        assert_eq!(table.background_plugins[0].id(), "health_probe");
        assert!(table.background_plugins[0].task_weight() > 0);
    }
}
