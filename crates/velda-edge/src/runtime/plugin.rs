use std::hash::{Hash, Hasher};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHasher};
use velda_core::{ProtocolFamily, StreamingMode};
use velda_plugin::{
    LoadedPlugin, RoutePluginPlan, build_route_plugin_plan, instantiate_plugin, wire_plugin_etps,
};
use velda_sync::domain::listener::ListenerConfig;
use velda_sync::domain::plugin::PluginConfig;
use velda_sync::domain::route::RouteConfig;
use velda_sync::domain::upstream::UpstreamConfig;

use crate::error::EdgeError;

#[derive(Clone, Default)]
pub struct PluginTable {
    pub routes: FxHashMap<u16, Arc<RoutePluginPlan>>,
    pub background_plugins: Vec<LoadedPlugin>,
    pub background_fingerprints: Vec<(String, u64)>,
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
    pub fn empty() -> Self {
        Self {
            routes: FxHashMap::default(),
            background_plugins: Vec::new(),
            background_fingerprints: Vec::new(),
            empty_plan: Arc::new(RoutePluginPlan::default()),
        }
    }

    #[inline(always)]
    pub fn get_plan(&self, route_id: u16) -> &Arc<RoutePluginPlan> {
        self.routes.get(&route_id).unwrap_or(&self.empty_plan)
    }
}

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
    let mut background_fingerprints = Vec::new();
    for plugin_cfg in plugins {
        if available_plugins.contains_key(&plugin_cfg.id) {
            return Err(EdgeError::InvalidConfig {
                detail: format!("Duplicate plugin ID '{}'", plugin_cfg.id),
            });
        }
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
            let mut h = FxHasher::default();
            plugin_cfg.id.hash(&mut h);
            plugin_cfg.kind.hash(&mut h);
            match &loaded {
                LoadedPlugin::Background(bg) => {
                    if let Ok(bytes) = serde_json::to_vec(&plugin_cfg.config) {
                        bytes.hash(&mut h);
                    }
                    for etp_id in bg.etp_ids() {
                        etp_id.hash(&mut h);
                        if let Some(inst) = etp_registry.entries.get(etp_id) {
                            inst.fingerprint.hash(&mut h);
                        }
                    }
                }
                LoadedPlugin::PreRoute(p) => (Arc::as_ptr(p) as *const () as usize).hash(&mut h),
                LoadedPlugin::PreUpstream(p) => (Arc::as_ptr(p) as *const () as usize).hash(&mut h),
                LoadedPlugin::PostResponse(p) => {
                    (Arc::as_ptr(p) as *const () as usize).hash(&mut h)
                }
            }
            background_fingerprints.push((plugin_cfg.id.clone(), h.finish()));
            background_plugins.push(loaded.clone());
        }
        available_plugins.insert(plugin_cfg.id.clone(), loaded);
    }

    wire_plugin_etps(&available_plugins, etp_registry).map_err(|e| EdgeError::InvalidConfig {
        detail: format!("Failed to wire plugin ETPs: {e}"),
    })?;

    let socket_manager = velda_sock::socket::global_socket_manager();
    let mut desired_traffic = Vec::with_capacity(listeners.len());
    for l in listeners {
        if let Ok(addr) = l.address.parse::<std::net::SocketAddr>() {
            let (ip, port_be) = velda_sock::socket_addr_to_raw(addr);
            let proto = match l.transport.protocol.to_ascii_lowercase().as_str() {
                "udp" => velda_sock::socket::SocketProtocol::Udp,
                _ => velda_sock::socket::SocketProtocol::Tcp,
            };
            desired_traffic.push((ip, port_be, proto, l.id.clone()));
        }
    }
    socket_manager
        .replace_traffic_sockets(&desired_traffic)
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Ingress listener port conflict: {e}"),
        })?;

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
        background_fingerprints,
        empty_plan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_plugins() {
        let probe_sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let probe_addr = probe_sock.local_addr().unwrap();
        drop(probe_sock);

        let plugins = vec![PluginConfig {
            id: "health_probe".into(),
            kind: "health_probe".into(),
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

    #[test]
    fn route_plugin_plans() {
        use velda_core::StreamingMode;
        use velda_sync::domain::listener::{
            ListenerApplicationConfig, ListenerConfig, ListenerTransportConfig,
        };
        use velda_sync::domain::route::{RouteConfig, RouteMatch, RouteTimeouts};
        use velda_sync::domain::upstream::parse_upstreams;

        let upstream_entries: Vec<serde_json::Value> =
            ["orders-v1", "orders-v2", "payments-v1", "payments-v2"]
                .into_iter()
                .map(|id| {
                    serde_json::json!({
                        "id": id,
                        "mode": "endpoints",
                        "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                        "endpoints": [{ "address": "127.0.0.1:8081", "weight": 100 }],
                        "load_balancer": { "algorithm": "round_robin" },
                        "timeouts": { "connect_ms": 2000, "request_ms": 5000, "idle_ms": 30000 }
                    })
                })
                .collect();
        let upstreams = parse_upstreams(
            serde_json::json!({
                "schema_version": 1,
                "upstreams": upstream_entries
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let listeners = vec![ListenerConfig {
            id: "http-in".into(),
            address: "0.0.0.0:8080".into(),
            transport: ListenerTransportConfig {
                protocol: "tcp".into(),
            },
            application: ListenerApplicationConfig {
                protocol: "http1".into(),
                version: None,
                streaming: StreamingMode::DISABLED,
            },
            tls: Default::default(),
            http1: None,
            http2: None,
            http3: None,
            grpc: None,
            raw: None,
            telemetry_sampling: None,
        }];
        let plugins = vec![
            PluginConfig {
                id: "ip-orders".into(),
                kind: "ip_filter".into(),
                config: serde_json::json!({
                    "mode": "allow",
                    "allow_cidrs": ["10.0.0.0/8"],
                    "deny_cidrs": []
                }),
            },
            PluginConfig {
                id: "ip-payments".into(),
                kind: "ip_filter".into(),
                config: serde_json::json!({
                    "mode": "deny",
                    "allow_cidrs": [],
                    "deny_cidrs": ["203.0.113.0/24"]
                }),
            },
            PluginConfig {
                id: "canary-orders".into(),
                kind: "canary".into(),
                config: serde_json::json!({
                    "canary_upstream": "orders-v2",
                    "ratio": 100,
                    "rules": [],
                    "hash_headers": ["x-user-id"]
                }),
            },
            PluginConfig {
                id: "canary-payments".into(),
                kind: "canary".into(),
                config: serde_json::json!({
                    "canary_upstream": "payments-v2",
                    "ratio": 500,
                    "rules": [],
                    "hash_headers": ["x-tenant-id"]
                }),
            },
            PluginConfig {
                id: "cors-orders".into(),
                kind: "cors".into(),
                config: serde_json::json!({
                    "allow_origins": ["https://orders.example.com"],
                    "allow_credentials": false,
                    "expose_headers": []
                }),
            },
        ];
        let routes = vec![
            RouteConfig {
                id: "orders".into(),
                kind: "l7".into(),
                listener: "http-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/orders".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "orders-v1".into(),
                session_affinity: None,
                plugins: vec![
                    "ip-orders".into(),
                    "canary-orders".into(),
                    "cors-orders".into(),
                ],
            },
            RouteConfig {
                id: "payments".into(),
                kind: "l7".into(),
                listener: "http-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/payments".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "payments-v1".into(),
                session_affinity: None,
                plugins: vec!["ip-payments".into(), "canary-payments".into()],
            },
        ];

        let table = build_plugin_table(
            &plugins,
            &routes,
            &upstreams,
            &listeners,
            &velda_etp::EtpRegistry::default(),
        )
        .expect("multi-instance plugin table must build");

        let plan_orders = table.get_plan(0);
        assert_eq!(
            plan_orders.pre_route_hooks.as_ref().unwrap()[0].id(),
            "ip-orders"
        );
        assert_eq!(
            plan_orders.pre_upstream_hooks.as_ref().unwrap()[0].id(),
            "canary-orders"
        );
        assert_eq!(
            plan_orders.post_response_hooks.as_ref().unwrap()[0].id(),
            "cors-orders"
        );

        let plan_payments = table.get_plan(1);
        assert_eq!(
            plan_payments.pre_route_hooks.as_ref().unwrap()[0].id(),
            "ip-payments"
        );
        assert_eq!(
            plan_payments.pre_upstream_hooks.as_ref().unwrap()[0].id(),
            "canary-payments"
        );
        assert!(plan_payments.post_response_hooks.is_none());

        assert!(table.get_plan(999).is_empty());

        let dup = vec![plugins[0].clone(), plugins[0].clone()];
        assert!(
            build_plugin_table(
                &dup,
                &[],
                &upstreams,
                &listeners,
                &velda_etp::EtpRegistry::default()
            )
            .is_err()
        );
    }
}
