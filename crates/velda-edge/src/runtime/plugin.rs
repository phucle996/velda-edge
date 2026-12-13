use std::hash::{Hash, Hasher};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHasher};
use velda_core::{ProtocolFamily, StreamingMode};
use velda_plugin::{
    BackgroundPhasePlan, LoadedPlugin, MAX_GATEWAY_PLUGINS, MAX_PHASE_PLUGINS, PluginArena,
    RoutePluginPlan, TaskKind, TaskPlan, build_route_plugin_plan, build_route_plugin_plan_phased,
    build_task_plan, instantiate_plugin, wire_plugin_etps,
};
use velda_sync::domain::listener::ListenerConfig;
use velda_sync::domain::plugin::PluginConfig;
use velda_sync::domain::route::RouteConfig;
use velda_sync::domain::upstream::UpstreamConfig;

use crate::error::EdgeError;

#[derive(Clone)]
pub struct PluginTable {
    pub arena: Arc<PluginArena>,
    pub routes: Box<[Arc<RoutePluginPlan>]>,
    pub background: BackgroundPhasePlan,
    pub task_plan: TaskPlan,
    pub background_fingerprints: Vec<(String, u64)>,
    pub custom_plugins: Vec<Arc<velda_plugin::CustomScriptPlugin>>,
    pub empty_plan: Arc<RoutePluginPlan>,
}

impl Default for PluginTable {
    fn default() -> Self {
        Self::empty()
    }
}

impl std::fmt::Debug for PluginTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginTable")
            .field("arena_count", &self.arena.len())
            .field("routes_count", &self.routes.len())
            .field("background_count", &self.background.plugins.len())
            .field("task_specs_count", &self.task_plan.specs.len())
            .field("custom_plugins_count", &self.custom_plugins.len())
            .finish()
    }
}

impl PluginTable {
    pub fn empty() -> Self {
        Self {
            arena: PluginArena::empty(),
            routes: Box::new([]),
            background: BackgroundPhasePlan::default(),
            task_plan: TaskPlan::default(),
            background_fingerprints: Vec::new(),
            custom_plugins: Vec::new(),
            empty_plan: Arc::new(RoutePluginPlan::default()),
        }
    }

    #[inline(always)]
    pub fn get_plan(&self, route_id: u16) -> &Arc<RoutePluginPlan> {
        self.routes
            .get(route_id as usize)
            .unwrap_or(&self.empty_plan)
    }
}

pub fn build_plugin_table(
    plugins: &[PluginConfig],
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    listeners: &[ListenerConfig],
    etp_registry: &velda_etp::EtpRegistry,
) -> Result<PluginTable, EdgeError> {
    build_plugin_table_with_keyring(
        plugins,
        routes,
        upstreams,
        listeners,
        etp_registry,
        &velda_seal::SealKeyring::empty(),
    )
}

pub fn build_plugin_table_with_keyring(
    plugins: &[PluginConfig],
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    listeners: &[ListenerConfig],
    etp_registry: &velda_etp::EtpRegistry,
    keyring: &velda_seal::SealKeyring,
) -> Result<PluginTable, EdgeError> {
    if plugins.len() > MAX_GATEWAY_PLUGINS {
        return Err(EdgeError::InvalidConfig {
            detail: format!(
                "Gateway declares {} plugins, exceeding hard u8 arena limit ({MAX_GATEWAY_PLUGINS})",
                plugins.len()
            ),
        });
    }

    let upstream_ids: Vec<&str> = upstreams.iter().map(|u| u.id.as_str()).collect();
    let mut loaded_list = Vec::with_capacity(plugins.len());
    let mut custom_plugins = Vec::new();
    let mut bg_indices: Vec<u8> = Vec::new();

    for (i, plugin_cfg) in plugins.iter().enumerate() {
        let mut runtime_cfg = plugin_cfg.clone();
        let aad = velda_seal::aad_plugin(&runtime_cfg.id);
        keyring
            .unseal_json_in_place(&mut runtime_cfg.config, aad.as_bytes())
            .map_err(|e| EdgeError::InvalidConfig {
                detail: format!(
                    "Failed to unseal secrets for plugin '{}': {e}",
                    runtime_cfg.id
                ),
            })?;
        let loaded = instantiate_plugin(&runtime_cfg, &upstream_ids).map_err(|e| {
            EdgeError::InvalidConfig {
                detail: format!("Failed to instantiate plugin '{}': {e}", runtime_cfg.id),
            }
        })?;
        if loaded.run_in_background() {
            if bg_indices.len() >= MAX_PHASE_PLUGINS {
                return Err(EdgeError::InvalidConfig {
                    detail: format!("Background phase exceeds max {MAX_PHASE_PLUGINS} plugins"),
                });
            }
            bg_indices.push(i as u8);
        }
        if let LoadedPlugin::Custom(ref c) = loaded
            && let Some(script) = c.as_script()
        {
            custom_plugins.push(Arc::clone(script));
        }
        loaded_list.push(loaded);
    }

    let arena =
        Arc::new(
            PluginArena::from_plugins(loaded_list).map_err(|e| EdgeError::InvalidConfig {
                detail: format!("Failed to build plugin arena: {e}"),
            })?,
        );

    wire_plugin_etps(&arena, etp_registry).map_err(|e| EdgeError::InvalidConfig {
        detail: format!("Failed to wire plugin ETPs: {e}"),
    })?;

    let task_plan = build_task_plan(&arena, &bg_indices).map_err(|e| EdgeError::InvalidConfig {
        detail: format!("Failed to build plugin task plan: {e}"),
    })?;

    let mut background_fingerprints = Vec::new();
    for spec in &task_plan.specs {
        if spec.weight == 0 || spec.kind == TaskKind::None {
            continue;
        }
        let idx = spec.plugin_idx as usize;
        let plugin_cfg = &plugins[idx];
        let loaded = &arena.plugins[idx];
        let mut h = FxHasher::default();
        plugin_cfg.id.hash(&mut h);
        plugin_cfg.kind.hash(&mut h);
        spec.weight.hash(&mut h);
        match loaded {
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
            LoadedPlugin::PostResponse(p) => (Arc::as_ptr(p) as *const () as usize).hash(&mut h),
            LoadedPlugin::Custom(c) => c.ptr_id().hash(&mut h),
        }
        background_fingerprints.push((plugin_cfg.id.clone(), h.finish()));
    }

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

    let empty_plan = Arc::new(RoutePluginPlan {
        arena: Arc::clone(&arena),
        ..RoutePluginPlan::default()
    });
    let mut route_plans = Vec::with_capacity(routes.len());

    for route in routes {
        if route.plugins.is_empty() && route.phase_plugins.is_empty() {
            route_plans.push(Arc::clone(&empty_plan));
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

        let plan = if !route.phase_plugins.is_empty() {
            build_route_plugin_plan_phased(
                &route.id,
                &route.phase_plugins.pre_route,
                &route.phase_plugins.pre_upstream,
                &route.phase_plugins.post_response,
                &arena,
                protocol_family,
                streaming_mode,
            )
        } else {
            build_route_plugin_plan(
                &route.id,
                &route.plugins,
                &arena,
                protocol_family,
                streaming_mode,
            )
        }
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Failed to build plugin plan for route '{}': {e}", route.id),
        })?;

        route_plans.push(Arc::new(plan));
    }

    Ok(PluginTable {
        arena,
        routes: route_plans.into_boxed_slice(),
        background: BackgroundPhasePlan {
            plugins: Arc::from(bg_indices),
        },
        task_plan,
        background_fingerprints,
        custom_plugins,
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

        assert_eq!(table.background.plugins.len(), 1);
        let idx = table.background.plugins[0];
        assert_eq!(table.arena.plugins[idx as usize].id(), "health_probe");
        let spec = table.task_plan.spec_for(idx).unwrap();
        assert_eq!(spec.kind, TaskKind::Static);
        assert!(spec.weight > 0);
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
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                plugins: vec![
                    "ip-orders".into(),
                    "canary-orders".into(),
                    "cors-orders".into(),
                ],
                phase_plugins: Default::default(),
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
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                plugins: vec!["ip-payments".into(), "canary-payments".into()],
                phase_plugins: Default::default(),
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
        let pre_o = plan_orders.pre_route_hooks.as_ref().unwrap()[0];
        let up_o = plan_orders.pre_upstream_hooks.as_ref().unwrap()[0];
        let post_o = plan_orders.post_response_hooks.as_ref().unwrap()[0];
        assert_eq!(plan_orders.arena.plugins[pre_o as usize].id(), "ip-orders");
        assert_eq!(
            plan_orders.arena.plugins[up_o as usize].id(),
            "canary-orders"
        );
        assert_eq!(
            plan_orders.arena.plugins[post_o as usize].id(),
            "cors-orders"
        );

        let plan_payments = table.get_plan(1);
        let pre_p = plan_payments.pre_route_hooks.as_ref().unwrap()[0];
        let up_p = plan_payments.pre_upstream_hooks.as_ref().unwrap()[0];
        assert_eq!(
            plan_payments.arena.plugins[pre_p as usize].id(),
            "ip-payments"
        );
        assert_eq!(
            plan_payments.arena.plugins[up_p as usize].id(),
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
