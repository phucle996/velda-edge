use std::collections::HashSet;
use std::sync::Arc;

use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};

use crate::capability::AccessLevel;
use crate::error::PluginError;
use crate::factory::LoadedPlugin;

pub const MAX_GATEWAY_PLUGINS: usize = 256;
pub const MAX_PHASE_PLUGINS: usize = 64;

#[derive(Default)]
pub struct PluginArena {
    pub plugins: Box<[LoadedPlugin]>,
    pub ids: Box<[Arc<str>]>,
}

impl PluginArena {
    pub fn empty() -> Arc<Self> {
        Arc::new(Self {
            plugins: Box::new([]),
            ids: Box::new([]),
        })
    }

    pub fn from_plugins(plugins: Vec<LoadedPlugin>) -> Result<Self, PluginError> {
        if plugins.len() > MAX_GATEWAY_PLUGINS {
            return Err(PluginError::Config(format!(
                "Gateway declares {} plugins, exceeding hard u8 arena limit ({MAX_GATEWAY_PLUGINS})",
                plugins.len()
            )));
        }
        let mut seen = HashSet::with_capacity(plugins.len());
        let mut ids = Vec::with_capacity(plugins.len());
        for p in &plugins {
            let id = p.id();
            if !seen.insert(id.to_string()) {
                return Err(PluginError::Config(format!("Duplicate plugin ID '{id}'")));
            }
            ids.push(Arc::<str>::from(id));
        }
        Ok(Self {
            plugins: plugins.into_boxed_slice(),
            ids: ids.into_boxed_slice(),
        })
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    #[inline(always)]
    pub fn get(&self, idx: u8) -> Option<&LoadedPlugin> {
        self.plugins.get(idx as usize)
    }

    #[inline]
    pub fn index_of(&self, id: &str) -> Option<u8> {
        self.ids
            .iter()
            .position(|existing| existing.as_ref() == id)
            .map(|i| i as u8)
    }
}

#[derive(Clone, Default)]
pub struct BackgroundPhasePlan {
    pub plugins: Arc<[u8]>,
}

#[derive(Clone)]
pub struct RoutePluginPlan {
    pub arena: Arc<PluginArena>,
    pub pre_route_hooks: Option<Arc<[u8]>>,
    pub pre_upstream_hooks: Option<Arc<[u8]>>,
    pub post_response_hooks: Option<Arc<[u8]>>,

    pub request_header_access: AccessLevel,
    pub request_payload_access: AccessLevel,
    pub response_header_access: AccessLevel,
    pub response_payload_access: AccessLevel,
}

impl Default for RoutePluginPlan {
    fn default() -> Self {
        Self {
            arena: PluginArena::empty(),
            pre_route_hooks: None,
            pre_upstream_hooks: None,
            post_response_hooks: None,
            request_header_access: AccessLevel::None,
            request_payload_access: AccessLevel::None,
            response_header_access: AccessLevel::None,
            response_payload_access: AccessLevel::None,
        }
    }
}

impl RoutePluginPlan {
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.pre_route_hooks.is_none()
            && self.pre_upstream_hooks.is_none()
            && self.post_response_hooks.is_none()
    }

    #[inline(always)]
    pub fn is_request_payload_passthrough(&self) -> bool {
        self.request_payload_access.is_none()
    }

    #[inline(always)]
    pub fn is_response_payload_passthrough(&self) -> bool {
        self.response_payload_access.is_none()
    }
}

pub async fn run_pre_route_plan(
    arena: &PluginArena,
    indices: &[u8],
    req: &mut L7Request,
) -> Action {
    for &idx in indices {
        let Some(plugin) = arena.plugins.get(idx as usize) else {
            continue;
        };
        let action = match plugin {
            LoadedPlugin::PreRoute(p) => p.on_request(req),
            LoadedPlugin::Custom(p) => match p.try_on_pre_route(req) {
                Some(a) => a,
                None => p.on_pre_route_async(req).await,
            },
            _ => continue,
        };
        match action {
            Action::Continue => continue,
            other => return other,
        }
    }
    Action::Continue
}

pub async fn run_pre_upstream_plan(
    arena: &PluginArena,
    indices: &[u8],
    req: &mut L7Request,
    targets: &mut u32,
) -> Action {
    for (pos, &idx) in indices.iter().enumerate() {
        let Some(plugin) = arena.plugins.get(idx as usize) else {
            continue;
        };
        let action = match plugin {
            LoadedPlugin::PreUpstream(p) => match p.try_on_upstream_request(req, targets) {
                Some(a) => a,
                None => p.on_upstream_request_async(req, targets).await,
            },
            LoadedPlugin::Custom(p) => match p.try_on_pre_upstream(req, targets) {
                Some(a) => a,
                None => p.on_pre_upstream_async(req, targets).await,
            },
            _ => continue,
        };
        match action {
            Action::Continue => continue,
            Action::Delay { duration, and_then } => {
                if matches!(*and_then, Action::Continue) && pos + 1 < indices.len() {
                    let next = Box::pin(run_pre_upstream_plan(
                        arena,
                        &indices[pos + 1..],
                        req,
                        targets,
                    ))
                    .await;
                    return Action::Delay {
                        duration,
                        and_then: Box::new(next),
                    };
                }
                return Action::Delay { duration, and_then };
            }
            other => {
                *targets = crate::pre_upstream::TARGETS_CANCELLED;
                return other;
            }
        }
    }
    Action::Continue
}

pub async fn run_post_response_plan(
    arena: &PluginArena,
    indices: &[u8],
    req_state: &RequestState,
    req_uri: &http::Uri,
    req_headers: &HeaderWorkspace,
    resp: &mut L7Response,
) {
    for &idx in indices {
        let Some(plugin) = arena.plugins.get(idx as usize) else {
            continue;
        };
        match plugin {
            LoadedPlugin::PostResponse(p) => p.on_response(req_state, req_uri, req_headers, resp),
            LoadedPlugin::Custom(p)
                if p.try_on_post_response(req_state, req_uri, req_headers, resp)
                    .is_none() =>
            {
                p.on_post_response_async(req_state, req_uri, req_headers, resp)
                    .await;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plan() {
        let plan = RoutePluginPlan::default();
        assert!(plan.is_empty());
        assert!(plan.pre_route_hooks.is_none());
        assert!(plan.pre_upstream_hooks.is_none());
        assert!(plan.post_response_hooks.is_none());
        assert!(plan.is_request_payload_passthrough());
        assert!(plan.is_response_payload_passthrough());
        assert_eq!(plan.request_header_access, AccessLevel::None);
        assert_eq!(plan.request_payload_access, AccessLevel::None);
        assert_eq!(plan.response_header_access, AccessLevel::None);
        assert_eq!(plan.response_payload_access, AccessLevel::None);
    }
}
