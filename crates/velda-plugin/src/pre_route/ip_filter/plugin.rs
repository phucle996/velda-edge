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
    pub id: String,
    pub mode: IpFilterMode,
    pub allow_cidrs: Vec<IpNetwork>,
    pub deny_cidrs: Vec<IpNetwork>,
    pub client_ip_source: ClientIpSource,
    pub allow_engine: IpFilterEngine,
    pub deny_engine: IpFilterEngine,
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
            allow_cidrs: config.allow_cidrs,
            deny_cidrs: config.deny_cidrs,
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

    #[inline(always)]
    pub fn matches_allow(&self, ip: super::stream::ParsedIp) -> bool {
        self.allow_engine.matches_ip(ip)
    }

    #[inline(always)]
    pub fn matches_deny(&self, ip: super::stream::ParsedIp) -> bool {
        self.deny_engine.matches_ip(ip)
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

    fn make_request_with_ip(ip: &str) -> L7Request {
        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(4),
            Body::Empty,
        );
        req.headers
            .insert("x-forwarded-for", HeaderValue::from_str(ip).unwrap());
        req
    }

    #[test]
    fn test_allow_list_mode() {
        let plugin = IpFilterPlugin::new(
            "ip-allow",
            IpFilterMode::AllowList,
            vec![
                IpNetwork::from_cidr("10.0.0.0/8").unwrap(),
                IpNetwork::from_cidr("192.168.1.0/24").unwrap(),
            ],
            vec![],
        );

        let mut req1 = make_request_with_ip("10.5.20.1");
        assert!(matches!(plugin.on_request(&mut req1), Action::Continue));

        let mut req2 = make_request_with_ip("192.168.1.50");
        assert!(matches!(plugin.on_request(&mut req2), Action::Continue));

        let mut req3 = make_request_with_ip("172.16.0.1");
        assert!(matches!(
            plugin.on_request(&mut req3),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_allow_list_mode_with_port_and_quotes() {
        let plugin = IpFilterPlugin::new(
            "ip-allow",
            IpFilterMode::AllowList,
            vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
            vec![],
        );

        let mut req1 = make_request_with_ip("10.5.20.1:44321");
        assert!(matches!(plugin.on_request(&mut req1), Action::Continue));

        let mut req2 = make_request_with_ip("\"10.5.20.1\"");
        assert!(matches!(plugin.on_request(&mut req2), Action::Continue));
    }

    #[test]
    fn test_deny_list_mode() {
        let plugin = IpFilterPlugin::new(
            "ip-deny",
            IpFilterMode::DenyList,
            vec![],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );

        let mut req1 = make_request_with_ip("203.0.113.5");
        assert!(matches!(
            plugin.on_request(&mut req1),
            Action::Status(InternalStatus::IpBlocked)
        ));

        let mut req2 = make_request_with_ip("8.8.8.8");
        assert!(matches!(plugin.on_request(&mut req2), Action::Continue));
    }

    #[test]
    fn test_dual_stack_mapped_ipv6_blocking() {
        let plugin = IpFilterPlugin::new(
            "ip-deny",
            IpFilterMode::DenyList,
            vec![],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );

        let mut req = make_request_with_ip("::ffff:203.0.113.5");
        assert!(matches!(
            plugin.on_request(&mut req),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_malformed_ip_rejection_anti_evasion() {
        let plugin = IpFilterPlugin::new(
            "ip-deny",
            IpFilterMode::DenyList,
            vec![],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );

        let mut req = make_request_with_ip("invalid_ip_format");
        assert!(matches!(
            plugin.on_request(&mut req),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_ip_filter_from_config() {
        let valid_json = serde_json::json!({
            "mode": "allow",
            "allow_cidrs": ["10.0.0.0/8", "192.168.1.0/24"],
            "deny_cidrs": ["10.99.0.0/16"],
            "client_ip_source": "x_forwarded_for"
        });
        let config = PluginConfig {
            id: "ip_filter".into(),
            kind: "ip_filter".into(),
            config: valid_json,
        };
        let plugin = IpFilterPlugin::from_config(&config).expect("valid config");
        assert_eq!(plugin.id, "ip_filter");
        assert_eq!(plugin.mode, IpFilterMode::AllowList);
        assert_eq!(plugin.allow_cidrs.len(), 2);
        assert_eq!(plugin.deny_cidrs.len(), 1);

        let incomplete_json = serde_json::json!({
            "mode": "allow"
        });
        let bad_config = PluginConfig {
            id: "ip_filter".into(),
            kind: "ip_filter".into(),
            config: incomplete_json,
        };
        assert!(IpFilterPlugin::from_config(&bad_config).is_err());
    }

    #[test]
    fn test_cve_vector_1_multi_hop_xff_spoofing_in_allow_mode() {
        let plugin = IpFilterPlugin::new(
            "ip-allow-strict",
            IpFilterMode::AllowList,
            vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
            vec![IpNetwork::from_cidr("10.99.0.0/16").unwrap()],
        );

        let mut legit_chain = make_request_with_ip("10.1.2.3, 10.4.5.6");
        assert!(matches!(
            plugin.on_request(&mut legit_chain),
            Action::Continue
        ));

        let mut spoofed_external = make_request_with_ip("10.1.2.3, 203.0.113.5");
        assert!(matches!(
            plugin.on_request(&mut spoofed_external),
            Action::Status(InternalStatus::IpBlocked)
        ));

        let mut spoofed_denied_hop = make_request_with_ip("10.1.2.3, 10.99.1.5");
        assert!(matches!(
            plugin.on_request(&mut spoofed_denied_hop),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_cve_vector_2_allow_exception_smuggling_in_deny_mode() {
        let plugin = IpFilterPlugin::new(
            "ip-deny-strict",
            IpFilterMode::DenyList,
            vec![IpNetwork::from_cidr("203.0.113.10/32").unwrap()],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );

        let mut legit_exception = make_request_with_ip("203.0.113.10");
        assert!(matches!(
            plugin.on_request(&mut legit_exception),
            Action::Continue
        ));

        let mut smuggled_exception = make_request_with_ip("203.0.113.10, 203.0.113.5");
        assert!(matches!(
            plugin.on_request(&mut smuggled_exception),
            Action::Status(InternalStatus::IpBlocked)
        ));

        let mut hidden_second_hop = make_request_with_ip("8.8.8.8, 203.0.113.5");
        assert!(matches!(
            plugin.on_request(&mut hidden_second_hop),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_cve_vector_3_cross_header_fallback_poisoning() {
        let plugin = IpFilterPlugin::with_config(
            "ip-allow-xff",
            IpFilterConfig {
                mode: IpFilterMode::AllowList,
                allow_cidrs: vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
                deny_cidrs: vec![],
                client_ip_source: ClientIpSource::XForwardedFor,
            },
        );

        let mut req = make_request_with_ip("malformed_poison_payload");
        req.headers
            .insert("x-real-ip", HeaderValue::from_static("10.0.0.1"));
        assert!(matches!(
            plugin.on_request(&mut req),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_cve_vector_4_duplicate_header_and_x_real_ip_list_smuggling() {
        let plugin_real_ip = IpFilterPlugin::with_config(
            "ip-allow-real-ip",
            IpFilterConfig {
                mode: IpFilterMode::AllowList,
                allow_cidrs: vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
                deny_cidrs: vec![],
                client_ip_source: ClientIpSource::XRealIp,
            },
        );

        let mut req_dup = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(4),
            Body::Empty,
        );
        req_dup
            .headers
            .append("x-real-ip", HeaderValue::from_static("10.0.0.1"));
        req_dup
            .headers
            .append("x-real-ip", HeaderValue::from_static("203.0.113.5"));
        assert!(matches!(
            plugin_real_ip.on_request(&mut req_dup),
            Action::Status(InternalStatus::IpBlocked)
        ));

        let mut req_comma = L7Request::new(
            Method::GET,
            Uri::from_static("/api/data"),
            Version::HTTP_11,
            velda_core::HeaderWorkspace::empty(4),
            Body::Empty,
        );
        req_comma.headers.insert(
            "x-real-ip",
            HeaderValue::from_static("10.0.0.1, 203.0.113.5"),
        );
        assert!(matches!(
            plugin_real_ip.on_request(&mut req_comma),
            Action::Status(InternalStatus::IpBlocked)
        ));
    }

    #[test]
    fn test_cve_vector_5_octal_ipv4_parser_differential_cve_2021_28918() {
        let plugin = IpFilterPlugin::new(
            "ip-allow-octal-defense",
            IpFilterMode::AllowList,
            vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
            vec![],
        );

        for octal_payload in ["010.0.0.1", "10.00.0.1", "10.0.0.01", "0177.0.0.1"] {
            let mut req = make_request_with_ip(octal_payload);
            assert!(
                matches!(
                    plugin.on_request(&mut req),
                    Action::Status(InternalStatus::IpBlocked)
                ),
                "Octal / leading-zero IPv4 payload '{octal_payload}' must be rejected"
            );
        }
    }

    #[test]
    fn test_cve_vector_6_port_userinfo_and_out_of_range_port_smuggling() {
        let plugin = IpFilterPlugin::new(
            "ip-allow-port-defense",
            IpFilterMode::AllowList,
            vec![
                IpNetwork::from_cidr("10.0.0.0/8").unwrap(),
                IpNetwork::from_cidr("2001:db8::/32").unwrap(),
            ],
            vec![],
        );

        for bad_port_payload in [
            "10.0.0.1:80@203.0.113.5",
            "10.0.0.1:0",
            "10.0.0.1:65536",
            "10.0.0.1:080",
            "10.0.0.1:",
            "10.0.0.1:443:80",
            "[2001:db8::1]:0",
            "[2001:db8::1]:70000",
            "[2001:db8::1]garbage",
            "[2001:db8::1]:80@evil",
        ] {
            let mut req = make_request_with_ip(bad_port_payload);
            assert!(
                matches!(
                    plugin.on_request(&mut req),
                    Action::Status(InternalStatus::IpBlocked)
                ),
                "Port smuggling payload '{bad_port_payload}' must be rejected"
            );
        }

        let mut valid_v6_port = make_request_with_ip("[2001:db8::1]:8443");
        assert!(matches!(
            plugin.on_request(&mut valid_v6_port),
            Action::Continue
        ));
    }

    #[test]
    fn test_cve_vector_7_ipv6_transition_tunneling_evasion_nat64_siit_compat() {
        let plugin = IpFilterPlugin::new(
            "ip-deny-tunnel-defense",
            IpFilterMode::DenyList,
            vec![],
            vec![IpNetwork::from_cidr("203.0.113.0/24").unwrap()],
        );

        for tunneled_payload in [
            "::ffff:203.0.113.5",
            "::ffff:cb00:7105",
            "::ffff:0:203.0.113.5",
            "::ffff:0:cb00:7105",
            "64:ff9b::203.0.113.5",
            "64:ff9b::cb00:7105",
            "::203.0.113.5",
            "::cb00:7105",
            "[64:ff9b::cb00:7105]:80",
        ] {
            let mut req = make_request_with_ip(tunneled_payload);
            assert!(
                matches!(
                    plugin.on_request(&mut req),
                    Action::Status(InternalStatus::IpBlocked)
                ),
                "IPv6-tunneled IPv4 payload '{tunneled_payload}' must be canonicalized and blocked"
            );
        }
    }

    #[test]
    fn test_cve_vector_8_hop_flood_and_trailing_garbage_dos() {
        let plugin = IpFilterPlugin::new(
            "ip-allow-dos-defense",
            IpFilterMode::AllowList,
            vec![IpNetwork::from_cidr("10.0.0.0/8").unwrap()],
            vec![],
        );

        let flood_17 = (0..17)
            .map(|i| format!("10.0.0.{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let mut req_flood = make_request_with_ip(&flood_17);
        assert!(matches!(
            plugin.on_request(&mut req_flood),
            Action::Status(InternalStatus::IpBlocked)
        ));

        for malformed_chain in [
            "10.0.0.1, ",
            ", 10.0.0.1",
            "10.0.0.1, , 10.0.0.2",
            "10.0.0.1, garbage",
        ] {
            let mut req = make_request_with_ip(malformed_chain);
            assert!(
                matches!(
                    plugin.on_request(&mut req),
                    Action::Status(InternalStatus::IpBlocked)
                ),
                "Malformed XFF chain '{malformed_chain}' must be rejected"
            );
        }
    }

    #[test]
    fn test_match_cidr_v4_all_register_tiers_equivalence() {
        let cidrs = [
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.1.0/24",
            "192.168.2.0/24",
            "192.168.3.0/24",
            "192.168.4.0/24",
            "192.168.5.0/24",
            "192.168.6.0/24",
            "192.168.7.0/24",
            "192.168.8.0/24",
            "203.0.113.0/24",
        ];
        let mut nets = Vec::new();
        let mut masks = Vec::new();
        for c in cidrs {
            if let IpNetwork::V4 { net, mask } = IpNetwork::from_cidr(c).unwrap() {
                nets.push(net);
                masks.push(mask);
            }
        }

        let match_ip = u32::from(std::net::Ipv4Addr::new(203, 0, 113, 42));
        let first_ip = u32::from(std::net::Ipv4Addr::new(10, 25, 1, 1));
        let miss_ip = u32::from(std::net::Ipv4Addr::new(8, 8, 8, 8));

        assert!(match_cidr_v4(match_ip, &nets, &masks));
        assert!(match_cidr_v4(first_ip, &nets, &masks));
        assert!(!match_cidr_v4(miss_ip, &nets, &masks));

        assert!(match_cidr_v4_64(match_ip, &nets, &masks));
        assert!(match_cidr_v4_64(first_ip, &nets, &masks));
        assert!(!match_cidr_v4_64(miss_ip, &nets, &masks));
    }
}
