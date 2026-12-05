use std::sync::Arc;
use velda_core::{Action, L7Request};

use crate::capability::{Direction, PluginCapability, SupportedProtocols};

pub mod cors_preflight;
pub mod https_redirect;
pub mod ip_filter;
pub mod method_filter;
pub mod resource_limit;
pub mod waf_lite;

pub use cors_preflight::{CorsPreflightPlugin, OriginPattern};
pub use https_redirect::{HttpsRedirectConfig, HttpsRedirectPlugin};
pub use ip_filter::{IpFilterMode, IpFilterPlugin};
pub use method_filter::{MethodFilterConfig, MethodFilterPlugin};
pub use resource_limit::{ResourceLimitPlugin, ResourceLimits};
pub use waf_lite::{WafLiteConfig, WafLitePlugin};

pub trait PreRoutePlugin: Send + Sync {
    fn id(&self) -> &str;

    fn on_request(&self, req: &mut L7Request) -> Action;

    fn capability(&self) -> PluginCapability;

    fn supported_protocols(&self) -> SupportedProtocols;

    #[inline(always)]
    fn direction(&self) -> Direction {
        Direction::Request
    }

    fn task_weight(&self) -> u8;

    #[inline]
    fn spawn_task(
        self: Arc<Self>,
        _handle: &crate::task::TaskHandle,
        _shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        None
    }
}

#[inline]
pub fn run_pre_route_plugins(chain: &[Arc<dyn PreRoutePlugin>], req: &mut L7Request) -> Action {
    for plugin in chain {
        match plugin.on_request(req) {
            Action::Continue => continue,
            action => return action,
        }
    }
    Action::Continue
}

#[inline]
pub fn owns_kind(kind: &str) -> bool {
    matches!(
        kind,
        "ip_filter"
            | "cors_preflight"
            | "resource_limit"
            | "waf_lite"
            | "method_filter"
            | "https_redirect"
    )
}

pub fn instantiate(
    config: &crate::config::PluginConfig,
) -> Result<Arc<dyn PreRoutePlugin>, crate::error::PluginError> {
    match config.kind.as_str() {
        "ip_filter" => Ok(Arc::new(IpFilterPlugin::from_config(config)?)),
        "cors_preflight" => Ok(Arc::new(CorsPreflightPlugin::from_config(config)?)),
        "resource_limit" => Ok(Arc::new(ResourceLimitPlugin::from_config(config)?)),
        "waf_lite" => Ok(Arc::new(WafLitePlugin::from_config(config)?)),
        "method_filter" => Ok(Arc::new(MethodFilterPlugin::from_config(config)?)),
        "https_redirect" => Ok(Arc::new(HttpsRedirectPlugin::from_config(config)?)),
        other => Err(crate::error::PluginError::Config(format!(
            "Unsupported pre_route plugin kind '{other}' for plugin '{}'",
            config.id
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use velda_core::Body;

    #[test]
    fn test_pre_route_ip_filter_execution() {
        let config = crate::config::PluginConfig {
            id: "ip-filter-edge".into(),
            kind: "ip_filter".into(),
            config: serde_json::json!({
                "mode": "deny",
                "allow_cidrs": [],
                "deny_cidrs": ["192.168.1.100/32"],
                "client_ip_source": "x_forwarded_for"
            }),
        };

        let plugin = instantiate(&config).expect("instantiate ip_filter");
        assert_eq!(plugin.id(), "ip-filter-edge");
        let chain: Vec<Arc<dyn PreRoutePlugin>> = vec![plugin];

        let mut headers = velda_core::HeaderWorkspace::empty(2);
        headers.insert("x-forwarded-for", "192.168.1.100".parse().unwrap());

        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/api/v1/resource"),
            Version::HTTP_11,
            headers,
            Body::Empty,
        );

        let action = run_pre_route_plugins(&chain, &mut req);
        match action {
            Action::Status(reason) => {
                assert_eq!(reason, velda_core::InternalStatus::IpBlocked);
            }
            _ => panic!("Expected Action::Status(IpBlocked)"),
        }
    }
}
