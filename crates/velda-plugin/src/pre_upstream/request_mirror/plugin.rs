use std::cell::Cell;

use velda_core::{Action, L7Request};

use super::config::{MethodMask, RequestMirrorConfig, compute_threshold_u64};
use super::validation::validate_request_mirror_config;
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::pre_upstream::targets::target_set_mirror;

thread_local! {
    static TEST_ENTROPY_STATE: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) };
}

#[cold]
#[inline(never)]
fn fallback_entropy_u64() -> u64 {
    TEST_ENTROPY_STATE.with(|c| {
        let mut x = c.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        c.set(x);
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    })
}

#[derive(Debug, Clone)]
pub struct RequestMirrorPlugin {
    id: String,
    mirror_upstream_id: u16,
    threshold_u64: u64,
    ignore_mask: MethodMask,
}

impl RequestMirrorPlugin {
    pub fn new(
        id: impl Into<String>,
        config: RequestMirrorConfig,
        mirror_upstream_id: u16,
    ) -> Result<Self, PluginError> {
        if config.mirror_upstream.trim().is_empty() {
            return Err(PluginError::Config(
                "mirror_upstream cannot be empty".to_string(),
            ));
        }
        if mirror_upstream_id == crate::pre_upstream::targets::TARGET_UNASSIGNED {
            return Err(PluginError::Config(
                "mirror_upstream_id cannot be 0xFFFF (UNASSIGNED)".to_string(),
            ));
        }
        if !(0.0..=100.0).contains(&config.sample_percent) || config.sample_percent.is_nan() {
            return Err(PluginError::Config(format!(
                "sample_percent ({}) must be in 0.0..=100.0",
                config.sample_percent
            )));
        }

        let threshold_u64 = compute_threshold_u64(config.sample_percent);
        let ignore_mask = MethodMask::from_methods(&config.ignore_methods);

        Ok(Self {
            id: id.into(),
            mirror_upstream_id,
            threshold_u64,
            ignore_mask,
        })
    }

    pub fn from_config(config: &PluginConfig, upstream_ids: &[&str]) -> Result<Self, PluginError> {
        let cfg = validate_request_mirror_config(&config.id, &config.config).map_err(|e| {
            PluginError::Config(format!(
                "Invalid request_mirror configuration for '{}': {e}",
                config.id
            ))
        })?;
        let trimmed = cfg.mirror_upstream.trim();
        let pos = upstream_ids
            .iter()
            .position(|u| *u == trimmed)
            .ok_or_else(|| {
                PluginError::Config(format!(
                    "Plugin '{}' targets mirror_upstream '{}', which does not exist in upstreams",
                    config.id, cfg.mirror_upstream
                ))
            })?;
        let dense_id = u16::try_from(pos).map_err(|_| {
            PluginError::Config(format!(
                "Upstream index for '{}' exceeds u16::MAX",
                cfg.mirror_upstream
            ))
        })?;
        Self::new(&config.id, cfg, dense_id)
    }

    #[inline(always)]
    fn should_mirror(&self, req: &L7Request) -> bool {
        if self.threshold_u64 == 0 || self.ignore_mask.matches(&req.method) {
            return false;
        }
        if self.threshold_u64 == u64::MAX {
            return true;
        }
        let entropy = velda_core::request_id::entropy(req.state.request_id);
        let sample_val = if entropy != 0 {
            entropy
        } else {
            fallback_entropy_u64()
        };
        sample_val < self.threshold_u64
    }
}

impl PreUpstreamPlugin for RequestMirrorPlugin {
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
        if self.should_mirror(req) {
            target_set_mirror(targets, self.mirror_upstream_id);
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
    use crate::pre_upstream::targets::{target_init, target_mirror, target_primary};
    use http::{HeaderValue, Method, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    fn make_req(method: Method, request_id: u128) -> L7Request {
        let mut h = HeaderWorkspace::empty(2);
        h.insert("host", HeaderValue::from_static("api.prod.internal"));
        let mut req = L7Request::new(
            method,
            Uri::from_static("/api/v1/orders"),
            Version::HTTP_11,
            h,
            Body::Bytes(bytes::Bytes::from_static(br#"{"item":"cpu"}"#)),
        );
        req.state.request_id = request_id;
        req
    }

    #[test]
    fn sample_mirror() {
        let cfg = PluginConfig {
            id: "request_mirror".into(),
            kind: "request_mirror".into(),
            config: serde_json::json!({
                "mirror_upstream": "orders-staging",
                "sample_percent": 100.0,
                "ignore_methods": ["DELETE"]
            }),
        };
        assert!(RequestMirrorPlugin::from_config(&cfg, &["orders-prod"]).is_err());
        let plugin =
            RequestMirrorPlugin::from_config(&cfg, &["orders-prod", "orders-staging"]).unwrap();
        assert_eq!(plugin.mirror_upstream_id, 1);

        let mut req_post = make_req(Method::POST, 0x1111_2222_3333_4444);
        let mut t_post = target_init(0);
        assert!(matches!(
            plugin.on_upstream_request(&mut req_post, &mut t_post),
            Action::Continue
        ));
        assert_eq!(target_primary(t_post), Some(0));
        assert_eq!(target_mirror(t_post), Some(1));

        let mut req_del = make_req(Method::DELETE, 99);
        let mut t_del = target_init(0);
        plugin.on_upstream_request(&mut req_del, &mut t_del);
        assert_eq!(target_mirror(t_del), None);

        let sampled = RequestMirrorPlugin::new(
            "mirror-pct",
            RequestMirrorConfig {
                mirror_upstream: "orders-staging".into(),
                sample_percent: 10.0,
                ignore_methods: vec![],
            },
            3,
        )
        .unwrap();
        let mut mirrored = 0usize;
        let total = 2_000usize;
        let mut state: u64 = 0x1234_5678_9ABC_DEF0;
        for i in 0..total {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let entropy = z ^ (z >> 31);
            let mut req = make_req(Method::GET, ((i as u128) << 64) | (entropy as u128).max(1));
            let mut targets = target_init(0);
            sampled.on_upstream_request(&mut req, &mut targets);
            if target_mirror(targets) == Some(3) {
                mirrored += 1;
            }
        }
        assert!((140..=260).contains(&mirrored), "got {mirrored}/{total}");
    }
}
