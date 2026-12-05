use std::sync::Arc;

use crate::capability::AccessLevel;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

#[derive(Clone, Default)]
pub struct RoutePluginPlan {
    pub pre_route_hooks: Option<Arc<[Arc<dyn PreRoutePlugin>]>>,
    pub pre_upstream_hooks: Option<Arc<[Arc<dyn PreUpstreamPlugin>]>>,
    pub post_response_hooks: Option<Arc<[Arc<dyn PostResponsePlugin>]>>,

    pub request_header_access: AccessLevel,
    pub request_payload_access: AccessLevel,
    pub response_header_access: AccessLevel,
    pub response_payload_access: AccessLevel,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_route_plugin_plan_passthrough_defaults() {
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
