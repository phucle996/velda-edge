use std::sync::Arc;

use crate::config::PluginConfig;
use rustc_hash::FxHashMap;
use velda_core::{ProtocolFamily, StreamingMode};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::error::PluginError;
use crate::plan::RoutePluginPlan;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

#[derive(Clone)]
pub enum LoadedPlugin {
    PreRoute(Arc<dyn PreRoutePlugin>),
    PreUpstream(Arc<dyn PreUpstreamPlugin>),
    PostResponse(Arc<dyn PostResponsePlugin>),
    Background(Arc<dyn crate::background::BackgroundPlugin>),
}

impl LoadedPlugin {
    pub fn id(&self) -> &str {
        match self {
            Self::PreRoute(p) => p.id(),
            Self::PreUpstream(p) => p.id(),
            Self::PostResponse(p) => p.id(),
            Self::Background(p) => p.id(),
        }
    }

    pub fn capability(&self) -> PluginCapability {
        match self {
            Self::PreRoute(p) => p.capability(),
            Self::PreUpstream(p) => p.capability(),
            Self::PostResponse(p) => p.capability(),
            Self::Background(p) => p.capability(),
        }
    }

    pub fn supported_protocols(&self) -> SupportedProtocols {
        match self {
            Self::PreRoute(p) => p.supported_protocols(),
            Self::PreUpstream(p) => p.supported_protocols(),
            Self::PostResponse(p) => p.supported_protocols(),
            Self::Background(p) => p.supported_protocols(),
        }
    }

    pub fn task_weight(&self) -> u8 {
        match self {
            Self::PreRoute(p) => p.task_weight(),
            Self::PreUpstream(p) => p.task_weight(),
            Self::PostResponse(p) => p.task_weight(),
            Self::Background(p) => p.task_weight(),
        }
    }

    pub fn spawn_task(
        self,
        handle: &crate::task::TaskHandle,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        match self {
            Self::PreRoute(p) => p.spawn_task(handle, shutdown),
            Self::PreUpstream(p) => p.spawn_task(handle, shutdown),
            Self::PostResponse(p) => p.spawn_task(handle, shutdown),
            Self::Background(p) => p.spawn_task(handle, shutdown),
        }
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
    available_plugins: &FxHashMap<String, LoadedPlugin>,
    route_protocol: ProtocolFamily,
    _route_streaming: StreamingMode,
) -> Result<RoutePluginPlan, PluginError> {
    let mut pre_route_list: Vec<Arc<dyn PreRoutePlugin>> = Vec::new();
    let mut pre_upstream_list: Vec<Arc<dyn PreUpstreamPlugin>> = Vec::new();
    let mut post_response_list: Vec<Arc<dyn PostResponsePlugin>> = Vec::new();

    for plugin_id in route_plugin_ids {
        let plugin = available_plugins
            .get(plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.clone()))?;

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
            LoadedPlugin::PreRoute(p) => {
                pre_route_list.push(p.clone());
            }
            LoadedPlugin::PreUpstream(p) => {
                pre_upstream_list.push(p.clone());
            }
            LoadedPlugin::PostResponse(p) => {
                post_response_list.push(p.clone());
            }
            LoadedPlugin::Background(_) => {
                return Err(PluginError::PhaseMismatch {
                    plugin_id: plugin_id.clone(),
                    expected: "traffic phase (pre_route, pre_upstream, or post_response)".into(),
                    actual: "background".into(),
                });
            }
        }
    }

    let mut req_header_access = AccessLevel::None;
    let mut req_payload_access = AccessLevel::None;

    for plugin in &pre_route_list {
        let cap = plugin.capability();
        req_header_access = req_header_access.union(cap.header);
        req_payload_access = req_payload_access.union(cap.payload);
    }

    for plugin in &pre_upstream_list {
        let cap = plugin.capability();
        req_header_access = req_header_access.union(cap.header);
        req_payload_access = req_payload_access.union(cap.payload);
    }

    let mut resp_header_access = AccessLevel::None;
    let mut resp_payload_access = AccessLevel::None;

    for plugin in &post_response_list {
        let cap = plugin.capability();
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
    available_plugins: &FxHashMap<String, LoadedPlugin>,
    etp_registry: &velda_etp::EtpRegistry,
) -> Result<(), PluginError> {
    for (id, plugin) in available_plugins {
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

    #[test]
    fn instantiate_plugins() {
        let p1 = instantiate_plugin(&jwt_cfg("jwt-users"), &[]).unwrap();
        assert_eq!(p1.id(), "jwt-users");
        assert!(matches!(p1, LoadedPlugin::PreUpstream(_)));

        let p2 = instantiate_plugin(&ip_cfg("ip-edge"), &[]).unwrap();
        assert!(matches!(p2, LoadedPlugin::PreRoute(_)));

        let p3 = instantiate_plugin(&cors_cfg("cors-edge"), &[]).unwrap();
        assert!(matches!(p3, LoadedPlugin::PostResponse(_)));

        let bad = PluginConfig {
            id: "x".into(),
            kind: "unknown_kind".into(),
            config: json!({}),
        };
        assert!(instantiate_plugin(&bad, &[]).is_err());
    }

    #[test]
    fn build_route_plan() {
        let mut available = FxHashMap::default();
        available.insert(
            "jwt-main".into(),
            instantiate_plugin(&jwt_cfg("jwt-main"), &[]).unwrap(),
        );
        available.insert(
            "ip-a".into(),
            instantiate_plugin(&ip_cfg("ip-a"), &[]).unwrap(),
        );
        available.insert(
            "ip-b".into(),
            instantiate_plugin(&ip_cfg("ip-b"), &[]).unwrap(),
        );
        available.insert(
            "cors".into(),
            instantiate_plugin(&cors_cfg("cors"), &[]).unwrap(),
        );

        let plan = build_route_plugin_plan(
            "route-1",
            &[
                "jwt-main".into(),
                "ip-b".into(),
                "ip-a".into(),
                "cors".into(),
            ],
            &available,
            ProtocolFamily::Http,
            StreamingMode::DISABLED,
        )
        .unwrap();

        let pre_route = plan.pre_route_hooks.as_ref().unwrap();
        assert_eq!((pre_route[0].id(), pre_route[1].id()), ("ip-b", "ip-a"));
        assert_eq!(
            plan.pre_upstream_hooks.as_ref().unwrap()[0].id(),
            "jwt-main"
        );
        assert_eq!(plan.post_response_hooks.as_ref().unwrap()[0].id(), "cors");
        assert!(!plan.is_empty());
        assert!(plan.is_request_payload_passthrough());
        assert!(plan.is_response_payload_passthrough());

        let missing = build_route_plugin_plan(
            "route-1",
            &["unknown".into()],
            &available,
            ProtocolFamily::Http,
            StreamingMode::DISABLED,
        );
        assert!(matches!(missing, Err(PluginError::NotFound(_))));

        let mismatch = build_route_plugin_plan(
            "route-grpc",
            &["cors".into()],
            &available,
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
