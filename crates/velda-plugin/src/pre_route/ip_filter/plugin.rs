use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;
use velda_core::{Action, L7Request, Reason};

use super::config::{IpFilterConfig, IpFilterMode, IpNetwork, ParsedIp};
use super::engine::IpFilterEngine;
pub use super::engine::{match_cidr_v4, match_cidr_v4_64};

#[derive(Debug, Clone)]
pub struct IpFilterPlugin {
    id: String,
    mode: IpFilterMode,
    allow_engine: IpFilterEngine,
    deny_engine: IpFilterEngine,
}

impl IpFilterPlugin {
    pub fn new(
        id: impl Into<String>,
        mode: IpFilterMode,
        allow_cidrs: Vec<IpNetwork>,
        deny_cidrs: Vec<IpNetwork>,
    ) -> Self {
        Self::with_config(
            id,
            IpFilterConfig {
                mode,
                allow_cidrs,
                deny_cidrs,
            },
        )
    }

    pub fn with_config(id: impl Into<String>, config: IpFilterConfig) -> Self {
        let allow_engine = IpFilterEngine::from_cidrs(&config.allow_cidrs);
        let deny_engine = IpFilterEngine::from_cidrs(&config.deny_cidrs);

        Self {
            id: id.into(),
            mode: config.mode,
            allow_engine,
            deny_engine,
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_ip_filter_config(&config.id, &config.config)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Invalid ip_filter configuration for '{}': {e}",
                    config.id
                ))
            })?;

        let mode = match cfg.mode.to_ascii_lowercase().as_str() {
            "allow" => IpFilterMode::AllowList,
            "deny" => IpFilterMode::DenyList,
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{}': unsupported mode '{other}'",
                    config.id
                )));
            }
        };

        let mut allow_cidrs = Vec::with_capacity(cfg.allow_cidrs.len());
        for s in &cfg.allow_cidrs {
            let net = IpNetwork::from_cidr(s).map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{}' invalid allow_cidr '{s}': {e}",
                    config.id
                ))
            })?;
            allow_cidrs.push(net);
        }

        let mut deny_cidrs = Vec::with_capacity(cfg.deny_cidrs.len());
        for s in &cfg.deny_cidrs {
            let net = IpNetwork::from_cidr(s).map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{}' invalid deny_cidr '{s}': {e}",
                    config.id
                ))
            })?;
            deny_cidrs.push(net);
        }

        Ok(Self::with_config(
            &config.id,
            IpFilterConfig {
                mode,
                allow_cidrs,
                deny_cidrs,
            },
        ))
    }
}

impl PreRoutePlugin for IpFilterPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline(always)]
    fn on_request(&self, req: &mut L7Request) -> Action {
        let raw_ip = req.state.client_ip;
        if raw_ip == 0 {
            return match self.mode {
                IpFilterMode::AllowList => Action::Status(Reason::IpBlocked),
                IpFilterMode::DenyList => Action::Continue,
            };
        }

        let ip = ParsedIp::from_u128(raw_ip);
        let blocked = match self.mode {
            IpFilterMode::AllowList => {
                (!self.deny_engine.is_empty() && self.deny_engine.matches_ip(ip))
                    || !self.allow_engine.matches_ip(ip)
            }
            IpFilterMode::DenyList => {
                let excused = !self.allow_engine.is_empty() && self.allow_engine.matches_ip(ip);
                !excused && self.deny_engine.matches_ip(ip)
            }
        };

        if blocked {
            Action::Status(Reason::IpBlocked)
        } else {
            Action::Continue
        }
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::new(AccessLevel::None, AccessLevel::None)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_L7
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use velda_core::Body;

    fn make_req(ip: &str) -> L7Request {
        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(0),
            Body::Empty,
        );
        req.state.client_ip = velda_core::lut::ip::parse_ip_u128(ip.as_bytes()).unwrap();
        req
    }

    #[test]
    fn allow_and_deny_modes() {
        let allow = IpFilterPlugin::new(
            "ip-allow",
            IpFilterMode::AllowList,
            vec![
                IpNetwork::from_cidr("10.0.0.0/8").unwrap(),
                IpNetwork::from_cidr("2001:db8::/32").unwrap(),
            ],
            vec![IpNetwork::from_cidr("10.99.0.0/16").unwrap()],
        );
        for ok in ["10.5.20.1", "2001:db8::1"] {
            assert!(matches!(
                allow.on_request(&mut make_req(ok)),
                Action::Continue
            ));
        }
        for blocked in ["172.16.0.1", "10.99.1.5"] {
            assert!(matches!(
                allow.on_request(&mut make_req(blocked)),
                Action::Status(Reason::IpBlocked)
            ));
        }
        let mut unset = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(0),
            Body::Empty,
        );
        assert!(matches!(
            allow.on_request(&mut unset),
            Action::Status(Reason::IpBlocked)
        ));

        let deny = IpFilterPlugin::new(
            "ip-deny",
            IpFilterMode::DenyList,
            vec![IpNetwork::from_cidr("203.0.113.10/32").unwrap()],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );
        assert!(matches!(
            deny.on_request(&mut make_req("8.8.8.8")),
            Action::Continue
        ));
        assert!(matches!(
            deny.on_request(&mut make_req("203.0.113.10")),
            Action::Continue
        ));
        for blocked in ["203.0.113.5", "::ffff:203.0.113.5", "64:ff9b::cb00:7105"] {
            assert!(matches!(
                deny.on_request(&mut make_req(blocked)),
                Action::Status(Reason::IpBlocked)
            ));
        }
    }

    #[test]
    fn from_config() {
        let valid = PluginConfig {
            id: "ip_filter".into(),
            kind: "ip_filter".into(),
            config: serde_json::json!({
                "mode": "allow",
                "allow_cidrs": ["10.0.0.0/8", "192.168.1.0/24"],
                "deny_cidrs": ["10.99.0.0/16"]
            }),
        };
        let plugin = IpFilterPlugin::from_config(&valid).unwrap();
        assert_eq!(plugin.mode, IpFilterMode::AllowList);
        assert!(!plugin.allow_engine.is_empty());
        assert!(!plugin.deny_engine.is_empty());

        let bad = PluginConfig {
            id: "ip_filter".into(),
            kind: "ip_filter".into(),
            config: serde_json::json!({ "mode": "allow" }),
        };
        assert!(IpFilterPlugin::from_config(&bad).is_err());
    }
}
