use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use velda_core::{Action, L7Request};

use crate::capability::{Direction, PluginCapability, SupportedProtocols};

pub mod api_key_auth;
pub mod api_metering;
pub mod bot_detection;
pub mod canary;
pub mod csrf;
pub mod fault_injection;
pub mod header_mutation;
pub mod hmac_auth;
pub mod http_cache_lookup;
pub mod ja4_filter;
pub mod jwt_auth;
pub mod oauth2_introspection;
pub mod rate_limit;
pub mod request_mirror;
pub mod request_termination;
pub mod targets;
pub mod url_rewrite;

pub use api_key_auth::{ApiKeyAuthConfig, ApiKeyAuthPlugin, ApiKeyEntryConfig, ApiKeyMode};
pub use api_metering::{
    AccountState, ApiMeteringConfig, ApiMeteringPlugin, ExhaustedAction, MICRO_CREDITS_PER_UNIT,
    MeteringDecision, QuotaAlgorithm, QuotaWindowConfig, ShardedMeteringState, TierConfig,
};
pub use bot_detection::{
    BotDetectionConfig, BotDetectionMode, BotDetectionPlugin, BotDetectionPreset,
    BotDetectionThresholds, BotEscalationConfig, BotRuleConfig, BotRuleWhen,
};
pub use canary::{CanaryConfig, CanaryPlugin, HeaderRule};
pub use csrf::{CsrfConfig, CsrfPlugin};
pub use fault_injection::{
    FaultAbortConfig, FaultCondition, FaultDelayConfig, FaultHeaderMatchRule, FaultInjectionPlugin,
    IpRangeMatcher,
};
pub use header_mutation::{HeaderMutationConfig, HeaderMutationPlugin};
pub use hmac_auth::{HmacAuthConfig, HmacAuthPlugin, HmacCredentialConfig};
pub use http_cache_lookup::{HttpCacheLookupConfig, HttpCacheLookupPlugin};
pub use ja4_filter::{Ja4FilterConfig, Ja4FilterPlugin};
pub use jwt_auth::{JwtAlgorithm, JwtAuthPlugin, TokenSource};
pub use oauth2_introspection::{
    ClaimToHeaderConfig, IntrospectionCache, Oauth2IntrospectionConfig, Oauth2IntrospectionPlugin,
};
pub use rate_limit::{
    FallbackBehavior, KeyStrategy, RateLimitAlgorithm, RateLimitConfig, RateLimitPlugin,
};
pub use request_mirror::{RequestMirrorConfig, RequestMirrorPlugin};
pub use request_termination::{RequestTerminationConfig, RequestTerminationPlugin};
pub use targets::{
    TARGET_UNASSIGNED, TARGETS_CANCELLED, target_cancel_all, target_init, target_mirror,
    target_pair, target_primary, target_set_mirror, target_set_primary,
};
pub use url_rewrite::{PathRewriteRule, QueryRewriteMode, UrlRewriteConfig, UrlRewritePlugin};

pub trait PreUpstreamPlugin: Send + Sync {
    fn id(&self) -> &str;

    fn on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Action;

    #[inline(always)]
    fn try_on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Option<Action> {
        Some(self.on_upstream_request(req, targets))
    }

    fn on_upstream_request_async<'a>(
        &'a self,
        req: &'a mut L7Request,
        targets: &'a mut u32,
    ) -> Pin<Box<dyn Future<Output = Action> + Send + 'a>> {
        let action = self.on_upstream_request(req, targets);
        Box::pin(async move { action })
    }

    fn capability(&self) -> PluginCapability;

    fn supported_protocols(&self) -> SupportedProtocols;

    #[inline(always)]
    fn direction(&self) -> Direction {
        Direction::Request
    }

    fn task_weight(&self) -> u8;

    #[inline]
    fn etp_id(&self) -> Option<&str> {
        None
    }

    #[inline]
    fn attach_etp(
        &self,
        _instance: &velda_etp::EtpInstance,
    ) -> Result<(), crate::error::PluginError> {
        Ok(())
    }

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
pub fn run_pre_upstream_plugins(
    chain: &[Arc<dyn PreUpstreamPlugin>],
    req: &mut L7Request,
    targets: &mut u32,
) -> Action {
    for (idx, plugin) in chain.iter().enumerate() {
        match plugin.on_upstream_request(req, targets) {
            Action::Continue => continue,
            Action::Delay { duration, and_then } => {
                if and_then.is_continue() {
                    let next = run_pre_upstream_plugins(&chain[idx + 1..], req, targets);
                    return Action::delay(duration, next);
                }
                target_cancel_all(targets);
                return Action::Delay { duration, and_then };
            }
            action => {
                target_cancel_all(targets);
                return action;
            }
        }
    }
    Action::Continue
}

#[inline]
pub async fn run_pre_upstream_plugins_async(
    chain: &[Arc<dyn PreUpstreamPlugin>],
    req: &mut L7Request,
    targets: &mut u32,
) -> Action {
    for plugin in chain {
        let res = match plugin.try_on_upstream_request(req, targets) {
            Some(action) => action,
            None => plugin.on_upstream_request_async(req, targets).await,
        };
        match res {
            Action::Continue => continue,
            Action::Delay { duration, and_then } => {
                tokio::time::sleep(duration).await;
                match *and_then {
                    Action::Continue => continue,
                    other => {
                        target_cancel_all(targets);
                        return other;
                    }
                }
            }
            action => {
                target_cancel_all(targets);
                return action;
            }
        }
    }
    Action::Continue
}

#[inline]
pub fn owns_kind(kind: &str) -> bool {
    matches!(
        kind,
        "api_key_auth"
            | "jwt_auth"
            | "rate_limit"
            | "header_mutation"
            | "canary"
            | "request_mirror"
            | "url_rewrite"
            | "http_cache_lookup"
            | "fault_injection"
            | "request_termination"
            | "csrf"
            | "hmac_auth"
            | "oauth2_introspection"
            | "api_metering"
            | "ja4_filter"
            | "bot_detection"
    )
}

pub fn task_descriptor(config: &crate::config::PluginConfig) -> crate::task::PluginTaskDescriptor {
    use crate::task::{MAX_TASK_WEIGHT, PluginTaskDescriptor, TaskPlane};
    let obj = config.config.as_object();
    let code_weight = match config.kind.as_str() {
        "rate_limit" => {
            let has_etp = obj
                .and_then(|m| m.get("etp_id"))
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            if has_etp {
                obj.and_then(|m| m.get("task_weight"))
                    .and_then(|v| v.as_u64())
                    .map(|w| w.min(MAX_TASK_WEIGHT as u64) as u8)
                    .unwrap_or(20)
            } else {
                0
            }
        }
        "api_metering" => {
            let has_etp = obj
                .and_then(|m| m.get("etp_id"))
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            if has_etp {
                obj.and_then(|m| m.get("task_weight"))
                    .and_then(|v| v.as_u64())
                    .map(|w| w.clamp(1, MAX_TASK_WEIGHT as u64) as u8)
                    .unwrap_or(15)
            } else {
                0
            }
        }
        "jwt_auth" => {
            let is_external = obj
                .and_then(|m| m.get("mode"))
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("external"));
            if is_external {
                obj.and_then(|m| m.get("task_weight"))
                    .and_then(|v| v.as_u64())
                    .map(|w| w.clamp(1, MAX_TASK_WEIGHT as u64) as u8)
                    .unwrap_or(15)
            } else {
                0
            }
        }
        _ => 0,
    };
    PluginTaskDescriptor {
        is_custom: false,
        is_background_phase: false,
        plane: if code_weight > 0 {
            TaskPlane::Shadow
        } else {
            TaskPlane::Frontline
        },
        code_weight,
        input_weight: 0,
    }
}

pub fn instantiate(
    config: &crate::config::PluginConfig,
    upstream_ids: &[&str],
) -> Result<Arc<dyn PreUpstreamPlugin>, crate::error::PluginError> {
    match config.kind.as_str() {
        "api_key_auth" => Ok(Arc::new(ApiKeyAuthPlugin::from_config(config)?)),
        "jwt_auth" => Ok(Arc::new(JwtAuthPlugin::from_config(config)?)),
        "rate_limit" => Ok(Arc::new(RateLimitPlugin::from_config(config)?)),
        "header_mutation" => Ok(Arc::new(HeaderMutationPlugin::from_config(config)?)),
        "canary" => Ok(Arc::new(CanaryPlugin::from_config(config, upstream_ids)?)),
        "request_mirror" => Ok(Arc::new(RequestMirrorPlugin::from_config(
            config,
            upstream_ids,
        )?)),
        "url_rewrite" => Ok(Arc::new(UrlRewritePlugin::from_config(config)?)),
        "http_cache_lookup" => Ok(Arc::new(HttpCacheLookupPlugin::from_config(config)?)),
        "fault_injection" => Ok(Arc::new(FaultInjectionPlugin::from_config(config)?)),
        "request_termination" => Ok(Arc::new(RequestTerminationPlugin::from_config(config)?)),
        "csrf" => Ok(Arc::new(CsrfPlugin::from_config(config)?)),
        "hmac_auth" => Ok(Arc::new(HmacAuthPlugin::from_config(config)?)),
        "oauth2_introspection" => Ok(Arc::new(Oauth2IntrospectionPlugin::from_config(config)?)),
        "api_metering" => Ok(Arc::new(ApiMeteringPlugin::from_config(config)?)),
        "ja4_filter" => Ok(Arc::new(Ja4FilterPlugin::from_config(config)?)),
        "bot_detection" => Ok(Arc::new(BotDetectionPlugin::from_config(config)?)),
        other => Err(crate::error::PluginError::Config(format!(
            "Unsupported pre_upstream plugin kind '{other}' for plugin '{}'",
            config.id
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header::HeaderName;
    use http::{HeaderValue, Method, StatusCode, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    #[test]
    fn run_chain() {
        let canary = Arc::new(
            CanaryPlugin::new(
                "canary",
                CanaryConfig {
                    canary_upstream: "prod-v2".into(),
                    ratio: 500,
                    rules: vec![HeaderRule {
                        header: HeaderName::from_static("x-canary"),
                        value: (*b"true").into(),
                    }],
                    hash_headers: vec![HeaderName::from_static("x-tenant")],
                },
                2,
            )
            .unwrap(),
        );
        let mirror = Arc::new(
            RequestMirrorPlugin::new(
                "mirror",
                RequestMirrorConfig {
                    mirror_upstream: "staging".into(),
                    sample_percent: 100.0,
                    ignore_methods: vec![],
                },
                5,
            )
            .unwrap(),
        );
        let terminate = Arc::new(
            RequestTerminationPlugin::new(
                "terminate",
                RequestTerminationConfig {
                    status_code: 503,
                    headers: std::collections::HashMap::new(),
                    body: "down".into(),
                    content_type: "text/plain".into(),
                },
            )
            .unwrap(),
        );

        let allow_chain: Vec<Arc<dyn PreUpstreamPlugin>> = vec![canary, mirror.clone()];
        let mut h = HeaderWorkspace::empty(2);
        h.insert("x-canary", HeaderValue::from_static("true"));
        let mut req = L7Request::new(
            Method::POST,
            Uri::from_static("/orders"),
            Version::HTTP_11,
            h,
            Body::Empty,
        );
        let mut targets = target_init(0);
        assert!(matches!(
            run_pre_upstream_plugins(&allow_chain, &mut req, &mut targets),
            Action::Continue
        ));
        assert_eq!(target_primary(targets), Some(2));
        assert_eq!(target_mirror(targets), Some(5));

        let stop_chain: Vec<Arc<dyn PreUpstreamPlugin>> = vec![mirror, terminate];
        let mut t2 = target_init(0);
        match run_pre_upstream_plugins(&stop_chain, &mut req, &mut t2) {
            Action::Respond(resp) => assert_eq!(resp.status, StatusCode::SERVICE_UNAVAILABLE),
            other => panic!("expected Respond(503), got {other:?}"),
        }
        assert_eq!(t2, TARGETS_CANCELLED);
    }
}
