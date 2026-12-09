use std::sync::Arc;

use velda_core::{ProtocolFamily, StreamingMode};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::custom::CustomPlugin;
use crate::error::PluginError;
use crate::plan::{MAX_PHASE_PLUGINS, PluginArena, RoutePluginPlan};
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

#[derive(Clone)]
pub enum LoadedPlugin {
    PreRoute(Arc<dyn PreRoutePlugin>),
    PreUpstream(Arc<dyn PreUpstreamPlugin>),
    PostResponse(Arc<dyn PostResponsePlugin>),
    Background(Arc<dyn crate::background::BackgroundPlugin>),
    Custom(CustomPlugin),
}

impl LoadedPlugin {
    #[inline]
    pub fn id(&self) -> &str {
        match self {
            Self::PreRoute(p) => p.id(),
            Self::PreUpstream(p) => p.id(),
            Self::PostResponse(p) => p.id(),
            Self::Background(p) => p.id(),
            Self::Custom(p) => p.id(),
        }
    }

    #[inline]
    pub fn is_custom(&self) -> bool {
        matches!(self, Self::Custom(_))
    }

    #[inline]
    pub fn capability(&self) -> PluginCapability {
        match self {
            Self::PreRoute(p) => p.capability(),
            Self::PreUpstream(p) => p.capability(),
            Self::PostResponse(p) => p.capability(),
            Self::Background(p) => p.capability(),
            Self::Custom(p) => p.capability(),
        }
    }

    #[inline]
    pub fn supported_protocols(&self) -> SupportedProtocols {
        match self {
            Self::PreRoute(p) => p.supported_protocols(),
            Self::PreUpstream(p) => p.supported_protocols(),
            Self::PostResponse(p) => p.supported_protocols(),
            Self::Background(p) => p.supported_protocols(),
            Self::Custom(p) => p.supported_protocols(),
        }
    }

    #[inline]
    pub fn code_task_weight(&self) -> u8 {
        match self {
            Self::PreRoute(p) => p.task_weight(),
            Self::PreUpstream(p) => p.task_weight(),
            Self::PostResponse(p) => p.task_weight(),
            Self::Background(p) => p.task_weight(),
            Self::Custom(p) => p.code_task_weight(),
        }
    }

    #[inline]
    pub fn input_task_weight(&self) -> u8 {
        match self {
            Self::Custom(p) => p.input_task_weight(),
            _ => 0,
        }
    }

    #[inline]
    pub fn task_weight(&self) -> u8 {
        self.code_task_weight()
    }

    #[inline]
    pub fn run_in_background(&self) -> bool {
        match self {
            Self::Background(_) => true,
            Self::Custom(p) => p.run_in_background(),
            _ => false,
        }
    }

    pub fn spawn_task_with_weight(
        self,
        handle: &crate::task::TaskHandle,
        shutdown: tokio::sync::watch::Receiver<bool>,
        weight: u8,
    ) -> Option<tokio::task::JoinHandle<()>> {
        match self {
            Self::PreRoute(p) => p.spawn_task(handle, shutdown),
            Self::PreUpstream(p) => p.spawn_task(handle, shutdown),
            Self::PostResponse(p) => p.spawn_task(handle, shutdown),
            Self::Background(p) => p.spawn_task(handle, shutdown),
            Self::Custom(p) => p.spawn_task_with_weight(handle, shutdown, weight),
        }
    }

    pub fn spawn_task(
        self,
        handle: &crate::task::TaskHandle,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let w = self.code_task_weight();
        self.spawn_task_with_weight(handle, shutdown, w)
    }

    pub fn background_plane(&self) -> crate::background::BackgroundPlane {
        match self {
            Self::Background(p) => p.plane(),
            _ => crate::background::BackgroundPlane::Shadow,
        }
    }

    pub fn health_state(&self) -> Option<&crate::background::HealthState> {
        match self {
            Self::Background(p) => p.health_state(),
            _ => None,
        }
    }

    pub fn attach_worker_heartbeats(&self, heartbeats: Arc<velda_core::WorkerHeartbeats>) {
        if let Self::Background(p) = self {
            p.attach_worker_heartbeats(heartbeats);
        }
    }

    pub fn mgmt_config_fingerprint(&self) -> u64 {
        match self {
            Self::Background(p) => p.mgmt_config_fingerprint(),
            _ => 0,
        }
    }
}

pub fn describe_plugin_task(
    config: &PluginConfig,
) -> Result<crate::task::PluginTaskDescriptor, PluginError> {
    let kind = config.kind.trim();
    if crate::pre_route::owns_kind(kind) {
        Ok(crate::task::PluginTaskDescriptor::default())
    } else if crate::pre_upstream::owns_kind(kind) {
        Ok(crate::pre_upstream::task_descriptor(config))
    } else if crate::post_response::owns_kind(kind) {
        Ok(crate::post_response::task_descriptor(config))
    } else if crate::background::owns_kind(kind) {
        Ok(crate::background::task_descriptor(config))
    } else if crate::custom::owns_kind(kind) {
        crate::custom::task_descriptor(config)
    } else {
        Err(PluginError::Config(format!(
            "Unknown plugin kind '{}' for plugin '{}'",
            config.kind, config.id
        )))
    }
}

pub fn plan_tasks_from_configs(
    plugins: &[PluginConfig],
) -> Result<(Vec<u8>, crate::task::TaskPlan), PluginError> {
    let mut items = Vec::with_capacity(plugins.len());
    for p in plugins {
        items.push((p.id.as_str(), describe_plugin_task(p)?));
    }
    crate::task::plan_tasks_from_descriptors(&items)
}

pub fn instantiate_plugin(
    config: &PluginConfig,
    upstream_ids: &[&str],
) -> Result<LoadedPlugin, PluginError> {
    if config.id.trim().is_empty() {
        return Err(PluginError::Config("Plugin ID cannot be empty".into()));
    }
    let kind = config.kind.trim();
    if kind.is_empty() {
        return Err(PluginError::Config(format!(
            "Plugin '{}' kind cannot be empty",
            config.id
        )));
    }
    if crate::pre_route::owns_kind(kind) {
        crate::pre_route::instantiate(config).map(LoadedPlugin::PreRoute)
    } else if crate::pre_upstream::owns_kind(kind) {
        crate::pre_upstream::instantiate(config, upstream_ids).map(LoadedPlugin::PreUpstream)
    } else if crate::post_response::owns_kind(kind) {
        crate::post_response::instantiate(config).map(LoadedPlugin::PostResponse)
    } else if crate::background::owns_kind(kind) {
        crate::background::instantiate(config).map(LoadedPlugin::Background)
    } else if crate::custom::owns_kind(kind) {
        crate::custom::instantiate(config).map(LoadedPlugin::Custom)
    } else {
        Err(PluginError::Config(format!(
            "Unknown plugin kind '{}' for plugin '{}'",
            config.kind, config.id
        )))
    }
}

pub fn build_route_plugin_plan(
    route_id: &str,
    route_plugin_ids: &[String],
    arena: &Arc<PluginArena>,
    route_protocol: ProtocolFamily,
    _route_streaming: StreamingMode,
) -> Result<RoutePluginPlan, PluginError> {
    let mut pre_route_list: Vec<u8> = Vec::new();
    let mut pre_upstream_list: Vec<u8> = Vec::new();
    let mut post_response_list: Vec<u8> = Vec::new();

    for plugin_id in route_plugin_ids {
        let idx = arena
            .index_of(plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.clone()))?;
        let plugin = &arena.plugins[idx as usize];

        let supported = plugin.supported_protocols();
        if !supported.supports_family(route_protocol) {
            return Err(PluginError::ProtocolMismatch {
                plugin_id: plugin_id.clone(),
                route_id: route_id.to_string(),
                route_protocol,
                supported,
            });
        }

        match plugin {
            LoadedPlugin::PreRoute(_) => pre_route_list.push(idx),
            LoadedPlugin::PreUpstream(_) | LoadedPlugin::Custom(_) => pre_upstream_list.push(idx),
            LoadedPlugin::PostResponse(_) => post_response_list.push(idx),
            LoadedPlugin::Background(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "traffic phase (pre_route, pre_upstream, or post_response)".into(),
                    actual: "background".into(),
                });
            }
        }
    }

    finalize_route_plan(
        route_id,
        arena,
        pre_route_list,
        pre_upstream_list,
        post_response_list,
    )
}

pub fn build_route_plugin_plan_phased(
    route_id: &str,
    pre_route_ids: &[String],
    pre_upstream_ids: &[String],
    post_response_ids: &[String],
    arena: &Arc<PluginArena>,
    route_protocol: ProtocolFamily,
    _route_streaming: StreamingMode,
) -> Result<RoutePluginPlan, PluginError> {
    let mut pre_route_list: Vec<u8> = Vec::with_capacity(pre_route_ids.len());
    let mut pre_upstream_list: Vec<u8> = Vec::with_capacity(pre_upstream_ids.len());
    let mut post_response_list: Vec<u8> = Vec::with_capacity(post_response_ids.len());

    for plugin_id in pre_route_ids {
        let idx = arena
            .index_of(plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.clone()))?;
        let plugin = &arena.plugins[idx as usize];
        let supported = plugin.supported_protocols();
        if !supported.supports_family(route_protocol) {
            return Err(PluginError::ProtocolMismatch {
                plugin_id: plugin_id.clone(),
                route_id: route_id.to_string(),
                route_protocol,
                supported,
            });
        }
        match plugin {
            LoadedPlugin::PreRoute(_) | LoadedPlugin::Custom(_) => pre_route_list.push(idx),
            LoadedPlugin::PreUpstream(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_route or custom".into(),
                    actual: "pre_upstream".into(),
                });
            }
            LoadedPlugin::PostResponse(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_route or custom".into(),
                    actual: "post_response".into(),
                });
            }
            LoadedPlugin::Background(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_route or custom".into(),
                    actual: "background".into(),
                });
            }
        }
    }

    for plugin_id in pre_upstream_ids {
        let idx = arena
            .index_of(plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.clone()))?;
        let plugin = &arena.plugins[idx as usize];
        let supported = plugin.supported_protocols();
        if !supported.supports_family(route_protocol) {
            return Err(PluginError::ProtocolMismatch {
                plugin_id: plugin_id.clone(),
                route_id: route_id.to_string(),
                route_protocol,
                supported,
            });
        }
        match plugin {
            LoadedPlugin::PreUpstream(_) | LoadedPlugin::Custom(_) => pre_upstream_list.push(idx),
            LoadedPlugin::PreRoute(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_upstream or custom".into(),
                    actual: "pre_route".into(),
                });
            }
            LoadedPlugin::PostResponse(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_upstream or custom".into(),
                    actual: "post_response".into(),
                });
            }
            LoadedPlugin::Background(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "pre_upstream or custom".into(),
                    actual: "background".into(),
                });
            }
        }
    }

    for plugin_id in post_response_ids {
        let idx = arena
            .index_of(plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.clone()))?;
        let plugin = &arena.plugins[idx as usize];
        let supported = plugin.supported_protocols();
        if !supported.supports_family(route_protocol) {
            return Err(PluginError::ProtocolMismatch {
                plugin_id: plugin_id.clone(),
                route_id: route_id.to_string(),
                route_protocol,
                supported,
            });
        }
        match plugin {
            LoadedPlugin::PostResponse(_) | LoadedPlugin::Custom(_) => post_response_list.push(idx),
            LoadedPlugin::PreRoute(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "post_response or custom".into(),
                    actual: "pre_route".into(),
                });
            }
            LoadedPlugin::PreUpstream(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "post_response or custom".into(),
                    actual: "pre_upstream".into(),
                });
            }
            LoadedPlugin::Background(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "post_response or custom".into(),
                    actual: "background".into(),
                });
            }
        }
    }

    finalize_route_plan(
        route_id,
        arena,
        pre_route_list,
        pre_upstream_list,
        post_response_list,
    )
}

fn finalize_route_plan(
    route_id: &str,
    arena: &Arc<PluginArena>,
    pre_route_list: Vec<u8>,
    pre_upstream_list: Vec<u8>,
    post_response_list: Vec<u8>,
) -> Result<RoutePluginPlan, PluginError> {
    if pre_route_list.len() > MAX_PHASE_PLUGINS {
        return Err(PluginError::Config(format!(
            "Route '{route_id}' pre_route phase has {} plugins, exceeding max {MAX_PHASE_PLUGINS}",
            pre_route_list.len()
        )));
    }
    if pre_upstream_list.len() > MAX_PHASE_PLUGINS {
        return Err(PluginError::Config(format!(
            "Route '{route_id}' pre_upstream phase has {} plugins, exceeding max {MAX_PHASE_PLUGINS}",
            pre_upstream_list.len()
        )));
    }
    if post_response_list.len() > MAX_PHASE_PLUGINS {
        return Err(PluginError::Config(format!(
            "Route '{route_id}' post_response phase has {} plugins, exceeding max {MAX_PHASE_PLUGINS}",
            post_response_list.len()
        )));
    }

    let mut req_header_access = AccessLevel::None;
    let mut req_payload_access = AccessLevel::None;

    for &idx in &pre_route_list {
        let cap = arena.plugins[idx as usize].capability();
        req_header_access = req_header_access.union(cap.header);
        req_payload_access = req_payload_access.union(cap.payload);
    }

    for &idx in &pre_upstream_list {
        let cap = arena.plugins[idx as usize].capability();
        req_header_access = req_header_access.union(cap.header);
        req_payload_access = req_payload_access.union(cap.payload);
    }

    let mut resp_header_access = AccessLevel::None;
    let mut resp_payload_access = AccessLevel::None;

    for &idx in &post_response_list {
        let cap = arena.plugins[idx as usize].capability();
        resp_header_access = resp_header_access.union(cap.header);
        resp_payload_access = resp_payload_access.union(cap.payload);
    }

    let pre_route_hooks = if pre_route_list.is_empty() {
        None
    } else {
        Some(Arc::from(pre_route_list))
    };
    let pre_upstream_hooks = if pre_upstream_list.is_empty() {
        None
    } else {
        Some(Arc::from(pre_upstream_list))
    };
    let post_response_hooks = if post_response_list.is_empty() {
        None
    } else {
        Some(Arc::from(post_response_list))
    };

    Ok(RoutePluginPlan {
        arena: Arc::clone(arena),
        pre_route_hooks,
        pre_upstream_hooks,
        post_response_hooks,
        request_header_access: req_header_access,
        request_payload_access: req_payload_access,
        response_header_access: resp_header_access,
        response_payload_access: resp_payload_access,
    })
}

pub fn wire_plugin_etps(
    arena: &PluginArena,
    etp_registry: &velda_etp::EtpRegistry,
) -> Result<(), PluginError> {
    for plugin in arena.plugins.iter() {
        let id = plugin.id();
        let wire_one = |etp_id: &str| -> Result<(), PluginError> {
            let inst = etp_registry.entries.get(etp_id).ok_or_else(|| {
                PluginError::Config(format!(
                    "Plugin '{id}' requires etp_id '{etp_id}' in EtpRegistry, but none was found"
                ))
            })?;
            match plugin {
                LoadedPlugin::PreUpstream(pu) => pu.attach_etp(inst)?,
                LoadedPlugin::Background(bg) => bg.attach_etp(inst)?,
                LoadedPlugin::PostResponse(pr) => pr.attach_etp(inst)?,
                LoadedPlugin::Custom(c) => c.attach_etp(inst)?,
                LoadedPlugin::PreRoute(_) => {}
            }
            tracing::info!(
                plugin_id = %id,
                etp_id = %etp_id,
                etp_kind = %inst.kind,
                "Successfully wired ETP pool to plugin"
            );
            Ok(())
        };

        match plugin {
            LoadedPlugin::PreUpstream(pu) => {
                if let Some(etp_id) = pu.etp_id() {
                    wire_one(etp_id)?;
                }
            }
            LoadedPlugin::PostResponse(pr) => {
                if let Some(etp_id) = pr.etp_id() {
                    wire_one(etp_id)?;
                }
            }
            LoadedPlugin::Custom(c) => {
                if let Some(etp_id) = c.etp_id() {
                    wire_one(etp_id)?;
                }
            }
            LoadedPlugin::Background(bg) => {
                let mut seen: Vec<&str> = Vec::new();
                for etp_id in bg.etp_ids() {
                    if !seen.contains(&etp_id) {
                        seen.push(etp_id);
                        wire_one(etp_id)?;
                    }
                }
            }
            LoadedPlugin::PreRoute(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{TaskKind, TaskPlane, build_task_plan};
    use serde_json::json;

    fn jwt_cfg(id: &str) -> PluginConfig {
        PluginConfig {
            id: id.into(),
            kind: "jwt_auth".into(),
            config: json!({
                "algorithm": "HS256",
                "secret_key": "secret-12345678901234567890",
                "public_key_pem": null,
                "token_sources": [{ "type": "header", "name": "authorization", "prefix": "Bearer " }],
                "validate_exp": true,
                "clock_skew_secs": 60,
                "issuer": null,
                "audience": null,
                "claims_to_headers": {},
                "assert_claims": {},
                "cache_ttl_secs": 300
            }),
        }
    }

    fn ip_cfg(id: &str) -> PluginConfig {
        PluginConfig {
            id: id.into(),
            kind: "ip_filter".into(),
            config: json!({
                "mode": "allow",
                "allow_cidrs": ["127.0.0.1/32"],
                "deny_cidrs": []
            }),
        }
    }

    fn cors_cfg(id: &str) -> PluginConfig {
        PluginConfig {
            id: id.into(),
            kind: "cors".into(),
            config: json!({
                "allow_origins": ["https://example.com"],
                "allow_credentials": false,
                "expose_headers": []
            }),
        }
    }

    fn faas_cfg(id: &str, mode: &str, task_weight: u8, run_in_background: bool) -> PluginConfig {
        PluginConfig {
            id: id.into(),
            kind: "serverless_invoke".into(),
            config: json!({
                "etp_id": "etp-faas",
                "task_weight": task_weight,
                "run_in_background": run_in_background,
                "function_name": null,
                "qualifier": null,
                "path_override": null,
                "invocation_mode": mode,
                "payload_format": "raw_http",
                "timeout_ms": 5000,
                "max_request_body_bytes": 1048576,
                "max_response_body_bytes": 4194304,
                "forward_request_body": true,
                "forward_headers": [],
                "strip_headers": [],
                "extra_headers": {},
                "fallback_behavior": "fail_closed",
                "async_queue_capacity": 1024
            }),
        }
    }

    #[test]
    fn instantiate_plugins() {
        let p1 = instantiate_plugin(&jwt_cfg("jwt-users"), &[]).unwrap();
        assert_eq!(p1.id(), "jwt-users");
        assert!(matches!(p1, LoadedPlugin::PreUpstream(_)));

        let p2 = instantiate_plugin(&ip_cfg("ip-edge"), &[]).unwrap();
        assert!(matches!(p2, LoadedPlugin::PreRoute(_)));

        let p3 = instantiate_plugin(&cors_cfg("cors-edge"), &[]).unwrap();
        assert!(matches!(p3, LoadedPlugin::PostResponse(_)));

        let p4 = instantiate_plugin(&faas_cfg("faas-edge", "sync", 0, false), &[]).unwrap();
        assert!(matches!(p4, LoadedPlugin::Custom(_)));

        let bad = PluginConfig {
            id: "x".into(),
            kind: "unknown_kind".into(),
            config: json!({}),
        };
        assert!(instantiate_plugin(&bad, &[]).is_err());
    }

    #[test]
    fn build_route_plan_and_task_plan() {
        let arena = Arc::new(
            PluginArena::from_plugins(vec![
                instantiate_plugin(&jwt_cfg("jwt-main"), &[]).unwrap(),
                instantiate_plugin(&ip_cfg("ip-a"), &[]).unwrap(),
                instantiate_plugin(&ip_cfg("ip-b"), &[]).unwrap(),
                instantiate_plugin(&cors_cfg("cors"), &[]).unwrap(),
                instantiate_plugin(&faas_cfg("faas-hot", "async", 25, false), &[]).unwrap(),
                instantiate_plugin(&faas_cfg("faas-bg", "async", 25, true), &[]).unwrap(),
            ])
            .unwrap(),
        );

        let plan = build_route_plugin_plan(
            "route-1",
            &[
                "jwt-main".into(),
                "ip-b".into(),
                "ip-a".into(),
                "cors".into(),
            ],
            &arena,
            ProtocolFamily::Http,
            StreamingMode::DISABLED,
        )
        .unwrap();

        let pre_route = plan.pre_route_hooks.as_ref().unwrap();
        assert_eq!(
            (
                arena.plugins[pre_route[0] as usize].id(),
                arena.plugins[pre_route[1] as usize].id()
            ),
            ("ip-b", "ip-a")
        );
        let pre_up = plan.pre_upstream_hooks.as_ref().unwrap();
        assert_eq!(arena.plugins[pre_up[0] as usize].id(), "jwt-main");
        let post = plan.post_response_hooks.as_ref().unwrap();
        assert_eq!(arena.plugins[post[0] as usize].id(), "cors");

        let bg_indices = [arena.index_of("faas-bg").unwrap()];
        let task_plan = build_task_plan(&arena, &bg_indices).unwrap();

        // Hot-path custom plugin ignores w_input (25) -> 0 + w_code (10) = 10
        let hot_spec = task_plan
            .spec_for(arena.index_of("faas-hot").unwrap())
            .unwrap();
        assert_eq!(hot_spec.kind, TaskKind::Dynamic);
        assert_eq!(hot_spec.plane, TaskPlane::Shadow);
        assert_eq!(hot_spec.weight, 10);

        // Background custom plugin sums 0 + w_code (10) + w_input (25) = 35
        let bg_spec = task_plan
            .spec_for(arena.index_of("faas-bg").unwrap())
            .unwrap();
        assert_eq!(bg_spec.kind, TaskKind::Dynamic);
        assert_eq!(bg_spec.plane, TaskPlane::Shadow);
        assert_eq!(bg_spec.weight, 35);

        let missing = build_route_plugin_plan(
            "route-1",
            &["unknown".into()],
            &arena,
            ProtocolFamily::Http,
            StreamingMode::DISABLED,
        );
        assert!(matches!(missing, Err(PluginError::NotFound(_))));

        let mismatch = build_route_plugin_plan(
            "route-grpc",
            &["cors".into()],
            &arena,
            ProtocolFamily::Grpc,
            StreamingMode::DISABLED,
        );
        assert!(matches!(
            mismatch,
            Err(PluginError::ProtocolMismatch {
                route_protocol: ProtocolFamily::Grpc,
                ..
            })
        ));
    }
}
