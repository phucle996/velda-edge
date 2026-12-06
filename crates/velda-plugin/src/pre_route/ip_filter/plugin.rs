use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;
use velda_core::{Action, L7Request};

use super::config::{ClientIpSource, IpFilterConfig, IpFilterMode, IpNetwork};
use super::engine::IpFilterEngine;
pub use super::engine::{match_cidr_v4, match_cidr_v4_64};
use super::stream::evaluate_stream;

#[derive(Debug, Clone)]
pub struct IpFilterPlugin {
    id: String,
    mode: IpFilterMode,
    client_ip_source: ClientIpSource,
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
                client_ip_source: ClientIpSource::default(),
            },
        )
    }

    pub fn with_config(id: impl Into<String>, config: IpFilterConfig) -> Self {
        let allow_engine = IpFilterEngine::from_cidrs(&config.allow_cidrs);
        let deny_engine = IpFilterEngine::from_cidrs(&config.deny_cidrs);

        Self {
            id: id.into(),
            mode: config.mode,
            client_ip_source: config.client_ip_source,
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

        let client_ip_source = match cfg.client_ip_source.to_ascii_lowercase().as_str() {
            "x_real_ip" | "x-real-ip" | "real_ip" => ClientIpSource::XRealIp,
            "x_forwarded_for" | "x-forwarded-for" => ClientIpSource::XForwardedFor,
            other => {
                return Err(PluginError::Config(format!(
                    "Plugin '{}': unsupported client_ip_source '{other}'",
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
                client_ip_source,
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
        evaluate_stream(
            req,
            self.client_ip_source,
            self.mode,
            &self.allow_engine,
            &self.deny_engine,
        )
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
    use velda_core::{Body, InternalStatus};

    fn make_req(xff: &str) -> L7Request {
        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(4),
            Body::Empty,
        );
        req.headers
            .insert("x-forwarded-for", HeaderValue::from_str(xff).unwrap());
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
        for ok in [
            "10.5.20.1",
            "10.5.20.1:44321",
            "\"10.5.20.1\"",
            "10.1.2.3, 10.4.5.6",
            "[2001:db8::1]:8443",
        ] {
            assert!(matches!(
                allow.on_request(&mut make_req(ok)),
                Action::Continue
            ));
        }
        for blocked in ["172.16.0.1", "10.1.2.3, 203.0.113.5", "10.1.2.3, 10.99.1.5"] {
            assert!(matches!(
                allow.on_request(&mut make_req(blocked)),
                Action::Status(InternalStatus::IpBlocked)
            ));
        }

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
        for blocked in [
            "203.0.113.5",
            "203.0.113.10, 203.0.113.5",
            "::ffff:203.0.113.5",
            "64:ff9b::cb00:7105",
            "[64:ff9b::cb00:7105]:80",
        ] {
            assert!(matches!(
                deny.on_request(&mut make_req(blocked)),
                Action::Status(InternalStatus::IpBlocked)
            ));
        }
    }

    #[test]
    fn reject_malformed_and_spoofed() {
        let allow = IpFilterPlugin::new(
            "ip-allow",
            IpFilterMode::AllowList,
            vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
            vec![],
        );

        let flood_17 = (0..17)
            .map(|i| format!("10.0.0.{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        for bad in [
            "invalid_ip",
            "010.0.0.1",
            "10.0.0.1:0",
            "10.0.0.1:65536",
            "10.0.0.1:80@203.0.113.5",
            "10.0.0.1, ",
            ", 10.0.0.1",
            flood_17.as_str(),
        ] {
            assert!(matches!(
                allow.on_request(&mut make_req(bad)),
                Action::Status(InternalStatus::IpBlocked)
            ));
        }

        let mut cross_hdr = make_req("malformed");
        cross_hdr
            .headers
            .insert("x-real-ip", HeaderValue::from_static("10.0.0.1"));
        assert!(matches!(
            allow.on_request(&mut cross_hdr),
            Action::Status(InternalStatus::IpBlocked)
        ));

        let real_ip = IpFilterPlugin::with_config(
            "ip-real",
            IpFilterConfig {
                mode: IpFilterMode::AllowList,
                allow_cidrs: vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
                deny_cidrs: vec![],
                client_ip_source: ClientIpSource::XRealIp,
            },
        );
        let mut dup = L7Request::new(
            Method::GET,
            Uri::from_static("/api"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(4),
            Body::Empty,
        );
        dup.headers
            .append("x-real-ip", HeaderValue::from_static("10.0.0.1"));
        dup.headers
            .append("x-real-ip", HeaderValue::from_static("203.0.113.5"));
        assert!(matches!(
            real_ip.on_request(&mut dup),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn from_config() {
        let valid = PluginConfig {
            id: "ip_filter".into(),
            kind: "ip_filter".into(),
            config: serde_json::json!({
                "mode": "allow",
                "allow_cidrs": ["10.0.0.0/8", "192.168.1.0/24"],
                "deny_cidrs": ["10.99.0.0/16"],
                "client_ip_source": "x_forwarded_for"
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
