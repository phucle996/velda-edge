use velda_core::{Action, InternalStatus, L7Request};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::pre_upstream::ja4_filter::config::Ja4FilterConfig;

const LINEAR_SCAN_THRESHOLD: usize = 16;

#[derive(Debug, Clone)]
pub struct Ja4FilterPlugin {
    id: String,
    denied_ids: Box<[u64]>,
}

impl Ja4FilterPlugin {
    pub fn new(id: impl Into<String>, mut denied_ids: Vec<u64>) -> Self {
        denied_ids.retain(|&v| v != 0);
        denied_ids.sort_unstable();
        denied_ids.dedup();
        Self {
            id: id.into(),
            denied_ids: denied_ids.into_boxed_slice(),
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let parsed: Ja4FilterConfig =
            serde_json::from_value(config.config.clone()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid configuration for plugin '{}' (ja4_filter): {e}",
                    config.id
                ))
            })?;
        let denied_ids = parsed.compile_deny_ids()?;
        if denied_ids.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{}' (ja4_filter) requires at least one entry in 'deny'",
                config.id
            )));
        }
        Ok(Self {
            id: config.id.clone(),
            denied_ids,
        })
    }

    #[inline(always)]
    fn is_denied(&self, ja4: u64) -> bool {
        if self.denied_ids.len() <= LINEAR_SCAN_THRESHOLD {
            self.denied_ids.contains(&ja4)
        } else {
            self.denied_ids.binary_search(&ja4).is_ok()
        }
    }
}

impl PreUpstreamPlugin for Ja4FilterPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline]
    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        if !req.state.is_tls {
            return Action::Continue;
        }
        let ja4 = req.state.ja4;
        if ja4 == 0 || self.is_denied(ja4) {
            return Action::Status(InternalStatus::IpBlocked);
        }
        Action::Continue
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::new(AccessLevel::None, AccessLevel::None)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP.union(SupportedProtocols::GRPC)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use serde_json::json;
    use velda_core::{Body, HeaderWorkspace, ja4_fingerprint_id};

    fn make_req(is_tls: bool, ja4: u64) -> L7Request {
        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/login"),
            Version::HTTP_11,
            HeaderWorkspace::empty(0),
            Body::Empty,
        );
        req.state.is_tls = is_tls;
        req.state.ja4 = ja4;
        req
    }

    #[test]
    fn filter_ja4() {
        let fp_str = "t13d1516h2_8daaf6152771_e5627efa2ab1";
        let fp_id = ja4_fingerprint_id(fp_str);
        let hex_id = 0xdead_beef_cafe_babe_u64;

        let plugin = Ja4FilterPlugin::from_config(&PluginConfig {
            id: "ja4_filter".into(),
            kind: "ja4_filter".into(),
            config: json!({ "deny": [fp_str, format!("0x{hex_id:x}")] }),
        })
        .unwrap();
        let mut target = 0u32;

        for (is_tls, ja4, expect_block) in [
            (true, fp_id, true),
            (true, hex_id, true),
            (true, 0, true),
            (
                true,
                ja4_fingerprint_id("t13d1516h2_000000000000_000000000000"),
                false,
            ),
            (false, 0, false),
        ] {
            let mut req = make_req(is_tls, ja4);
            let act = plugin.on_upstream_request(&mut req, &mut target);
            assert_eq!(
                matches!(act, Action::Status(InternalStatus::IpBlocked)),
                expect_block
            );
        }

        let large = Ja4FilterPlugin::new("ja4-large", (1..=64u64).map(|i| i * 1000 + 7).collect());
        let mut req_hit = make_req(true, 32_007);
        assert!(matches!(
            large.on_upstream_request(&mut req_hit, &mut target),
            Action::Status(InternalStatus::IpBlocked)
        ));
        let mut req_miss = make_req(true, 32_008);
        assert!(matches!(
            large.on_upstream_request(&mut req_miss, &mut target),
            Action::Continue
        ));
    }
}
