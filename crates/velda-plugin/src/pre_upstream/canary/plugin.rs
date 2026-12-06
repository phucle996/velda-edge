use http::HeaderName;
use velda_core::{Action, L7Request};

use super::config::{CanaryConfig, HeaderRule, schema_to_config};
use super::hash::evaluate_permille;
use super::validation::validate_canary_config;
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::pre_upstream::targets::target_set_primary;
#[cfg(test)]
use crate::pre_upstream::targets::{target_init, target_mirror, target_primary};

#[derive(Debug)]
pub struct CanaryPlugin {
    id: String,
    canary_upstream_id: u16,
    ratio: u32,
    rules: Box<[HeaderRule]>,
    hash_headers: Box<[HeaderName]>,
}

impl CanaryPlugin {
    pub fn new(
        id: impl Into<String>,
        config: CanaryConfig,
        canary_upstream_id: u16,
    ) -> Result<Self, PluginError> {
        if config.canary_upstream.trim().is_empty() {
            return Err(PluginError::Config(
                "canary_upstream cannot be empty".to_string(),
            ));
        }
        if config.ratio == 0 || config.ratio >= 1000 {
            return Err(PluginError::Config(format!(
                "canary ratio ({}) must be in 1..=999",
                config.ratio
            )));
        }
        if config.hash_headers.is_empty() {
            return Err(PluginError::Config(
                "canary hash_headers cannot be empty".to_string(),
            ));
        }

        Ok(Self {
            id: id.into(),
            canary_upstream_id,
            ratio: config.ratio,
            rules: config.rules.into_boxed_slice(),
            hash_headers: config.hash_headers.into_boxed_slice(),
        })
    }

    pub fn from_config(config: &PluginConfig, upstream_ids: &[&str]) -> Result<Self, PluginError> {
        let schema = validate_canary_config(&config.id, &config.config)?;
        let cfg = schema_to_config(schema)?;
        let pos = upstream_ids
            .iter()
            .position(|u| *u == cfg.canary_upstream)
            .ok_or_else(|| {
                PluginError::Config(format!(
                    "Plugin '{}' targets canary_upstream '{}', which does not exist in upstreams",
                    config.id, cfg.canary_upstream
                ))
            })?;
        let dense_id = u16::try_from(pos).map_err(|_| {
            PluginError::Config(format!(
                "Upstream index for '{}' exceeds u16::MAX",
                cfg.canary_upstream
            ))
        })?;
        Self::new(&config.id, cfg, dense_id)
    }

    #[inline]
    fn should_route_to_canary(&self, req: &L7Request) -> bool {
        for rule in &self.rules {
            if rule_matches(req, rule) {
                return true;
            }
        }
        match evaluate_permille(req, &self.hash_headers) {
            Some(bucket) => bucket < self.ratio,
            None => false,
        }
    }
}

#[inline]
fn rule_matches(req: &L7Request, rule: &HeaderRule) -> bool {
    for val in req.headers.get_all(&rule.header) {
        if val
            .as_bytes()
            .trim_ascii()
            .eq_ignore_ascii_case(&rule.value)
        {
            return true;
        }
    }
    false
}

impl PreUpstreamPlugin for CanaryPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline]
    fn on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Action {
        if self.should_route_to_canary(req) {
            target_set_primary(targets, self.canary_upstream_id);
        }
        Action::Continue
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Read)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_L7
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{HeaderValue, Method, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    #[test]
    fn select_canary() {
        let low = CanaryPlugin::new(
            "canary-low",
            CanaryConfig {
                canary_upstream: "payments-v2".into(),
                ratio: 200,
                rules: vec![HeaderRule {
                    header: HeaderName::from_static("x-canary"),
                    value: (*b"v2").into(),
                }],
                hash_headers: vec![
                    HeaderName::from_static("x-tenant-id"),
                    HeaderName::from_static("x-user-id"),
                ],
            },
            2,
        )
        .unwrap();
        let high = CanaryPlugin::new(
            "canary-high",
            CanaryConfig {
                canary_upstream: "payments-v2".into(),
                ratio: 500,
                rules: Vec::new(),
                hash_headers: vec![
                    HeaderName::from_static("x-tenant-id"),
                    HeaderName::from_static("x-user-id"),
                ],
            },
            2,
        )
        .unwrap();

        let make_req = |pairs: &[(&'static str, &str)]| {
            let mut h = HeaderWorkspace::empty(4);
            for &(k, v) in pairs {
                h.insert(k, HeaderValue::from_str(v).unwrap());
            }
            L7Request::new(
                Method::GET,
                Uri::from_static("/v1/pay"),
                Version::HTTP_11,
                h,
                Body::Empty,
            )
        };

        let mut rule_req = make_req(&[("x-canary", " V2 ")]);
        let mut target = target_init(0);
        low.on_upstream_request(&mut rule_req, &mut target);
        assert_eq!(target_primary(target), Some(2));
        assert_eq!(target_mirror(target), None);

        let mut missing_req = make_req(&[("x-tenant-id", "acme")]);
        let mut t_miss = target_init(0);
        low.on_upstream_request(&mut missing_req, &mut t_miss);
        assert_eq!(target_primary(t_miss), Some(0));

        let mut hits = 0u64;
        let total = 2_000u64;
        let mut buf = itoa::Buffer::new();
        for uid in 1_000_000u64..(1_000_000 + total) {
            let mut req = make_req(&[
                ("x-tenant-id", "tenant-prod"),
                ("x-user-id", buf.format(uid)),
            ]);
            let mut t_low = target_init(0);
            let mut t_high = target_init(0);
            low.on_upstream_request(&mut req, &mut t_low);
            high.on_upstream_request(&mut req, &mut t_high);
            if target_primary(t_low) == Some(2) {
                hits += 1;
                assert_eq!(target_primary(t_high), Some(2));
            }
        }
        let permille = (hits as f64 / total as f64) * 1000.0;
        assert!((permille - 200.0).abs() < 35.0, "got {permille:.1}");
    }

    #[test]
    fn validate_config() {
        for bad in [
            serde_json::json!({ "canary_upstream": "v2", "ratio": 0, "rules": [], "hash_headers": ["x-user-id"] }),
            serde_json::json!({ "canary_upstream": "v2", "ratio": 1000, "rules": [], "hash_headers": ["x-user-id"] }),
            serde_json::json!({ "canary_upstream": "v2", "ratio": 200, "rules": [], "hash_headers": [] }),
            serde_json::json!({ "canary_upstream": "v2", "ratio": 200, "rules": [{ "name": "x-env", "value": "  " }], "hash_headers": ["x-user-id"] }),
            serde_json::json!({ "canary_upstream": "v2", "ratio": 200, "rules": [], "hash_headers": ["x-user-id"], "extra": true }),
        ] {
            assert!(validate_canary_config("c", &bad).is_err());
        }

        let cfg = PluginConfig {
            id: "canary_main".into(),
            kind: "canary".into(),
            config: serde_json::json!({
                "canary_upstream": "orders-v2",
                "ratio": 999,
                "rules": [{ "name": "x-canary", "value": "true" }],
                "hash_headers": ["x-tenant-id"]
            }),
        };
        assert!(CanaryPlugin::from_config(&cfg, &["orders-v1"]).is_err());
        let plugin = CanaryPlugin::from_config(&cfg, &["orders-v1", "orders-v2"]).unwrap();
        assert_eq!(plugin.canary_upstream_id, 1);
    }
}
