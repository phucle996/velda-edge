use crate::config::PluginConfig;
use velda_core::{Action, L7Request, Reason};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLimits {
    pub max_uri_length: usize,
    pub max_headers_count: usize,
    pub max_header_bytes: usize,
    pub max_single_header_bytes: usize,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_uri_length: 4096,
            max_headers_count: 64,
            max_header_bytes: 16384,
            max_single_header_bytes: 8192,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResourceLimitPlugin {
    id: String,
    limits: ResourceLimits,
}

impl ResourceLimitPlugin {
    pub fn new(id: impl Into<String>, limits: ResourceLimits) -> Self {
        Self {
            id: id.into(),
            limits,
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_resource_limit_config(&config.id, &config.config)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Invalid resource_limit configuration for '{}': {e}",
                    config.id
                ))
            })?;

        Ok(Self::new(
            &config.id,
            ResourceLimits {
                max_uri_length: cfg.max_uri_length,
                max_headers_count: cfg.max_headers_count,
                max_header_bytes: cfg.max_header_bytes,
                max_single_header_bytes: cfg.max_single_header_bytes,
            },
        ))
    }
}

impl PreRoutePlugin for ResourceLimitPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_request(&self, req: &mut L7Request) -> Action {
        let uri_len = req
            .uri
            .path_and_query()
            .map_or_else(|| req.uri.path().len(), |pq| pq.as_str().len())
            + req.uri.authority().map_or(0, |a| a.as_str().len());

        if uri_len > self.limits.max_uri_length {
            return Action::Status(Reason::UriTooLong);
        }

        let header_count = req.headers.len();
        if header_count > self.limits.max_headers_count {
            return Action::Status(Reason::HeaderFieldsTooLarge);
        }

        let mut name_totals: [(&str, usize); 64] = [("", 0); 64];
        let mut name_count = 0usize;
        let mut max_single_header_seen = 0usize;
        let mut total_header_bytes = 0usize;

        for (name, val) in &req.headers {
            let name_str = name.as_str();
            let name_len = name_str.len();
            let val_len = val.as_bytes().len();

            total_header_bytes += name_len + val_len + 4;
            max_single_header_seen = max_single_header_seen.max(name_len).max(val_len);

            if let Some(slot) = name_totals
                .get_mut(..name_count)
                .and_then(|s| s.iter_mut().find(|(n, _)| *n == name_str))
            {
                slot.1 += val_len + 2;
                max_single_header_seen = max_single_header_seen.max(slot.1);
            } else if let Some(slot) = name_totals.get_mut(name_count) {
                *slot = (name_str, val_len);
                name_count += 1;
            }
        }

        if (max_single_header_seen > self.limits.max_single_header_bytes)
            | (total_header_bytes > self.limits.max_header_bytes)
        {
            return Action::Status(Reason::HeaderFieldsTooLarge);
        }

        Action::Continue
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Read)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use serde_json::json;
    use velda_core::{Body, HeaderWorkspace};

    fn make_req(uri: &str, headers: HeaderWorkspace) -> L7Request {
        L7Request::new(
            Method::GET,
            uri.parse::<Uri>().unwrap(),
            Version::HTTP_11,
            headers,
            Body::Empty,
        )
    }

    #[test]
    fn enforce_limits() {
        let ok_plugin = ResourceLimitPlugin::new("rl", ResourceLimits::default());
        let mut h = HeaderWorkspace::empty(4);
        h.insert("accept", "application/json".parse().unwrap());
        assert!(matches!(
            ok_plugin.on_request(&mut make_req("/api/v1/users?page=1", h)),
            Action::Continue
        ));

        let uri_plugin = ResourceLimitPlugin::new(
            "rl",
            ResourceLimits {
                max_uri_length: 30,
                ..Default::default()
            },
        );
        assert!(matches!(
            uri_plugin.on_request(&mut make_req(
                "/api/v1/orders?filter_date=2026-10-19",
                HeaderWorkspace::empty(0),
            )),
            Action::Status(Reason::UriTooLong)
        ));
        assert!(matches!(
            uri_plugin.on_request(&mut make_req(
                "http://very-long-gateway-domain.example.com/api",
                HeaderWorkspace::empty(0),
            )),
            Action::Status(Reason::UriTooLong)
        ));

        let count_plugin = ResourceLimitPlugin::new(
            "rl",
            ResourceLimits {
                max_headers_count: 2,
                ..Default::default()
            },
        );
        let mut h_count = HeaderWorkspace::empty(4);
        for k in ["h1", "h2", "h3"] {
            h_count.insert(k, "v".parse().unwrap());
        }
        assert!(matches!(
            count_plugin.on_request(&mut make_req("/api", h_count)),
            Action::Status(Reason::HeaderFieldsTooLarge)
        ));

        let total_plugin = ResourceLimitPlugin::new(
            "rl",
            ResourceLimits {
                max_header_bytes: 40,
                ..Default::default()
            },
        );
        let mut h_total = HeaderWorkspace::empty(4);
        h_total.insert("x-h1", "01234567890123456789".parse().unwrap());
        h_total.insert("x-h2", "01234567890123456789".parse().unwrap());
        assert!(matches!(
            total_plugin.on_request(&mut make_req("/api", h_total)),
            Action::Status(Reason::HeaderFieldsTooLarge)
        ));

        let single_plugin = ResourceLimitPlugin::new(
            "rl",
            ResourceLimits {
                max_single_header_bytes: 30,
                max_header_bytes: 1024,
                ..Default::default()
            },
        );
        let mut h_name = HeaderWorkspace::empty(2);
        h_name.insert(
            http::header::HeaderName::from_bytes(b"x-an-extremely-long-header-name-bomb").unwrap(),
            "1".parse().unwrap(),
        );
        assert!(matches!(
            single_plugin.on_request(&mut make_req("/api", h_name)),
            Action::Status(Reason::HeaderFieldsTooLarge)
        ));

        let mut h_frag = HeaderWorkspace::empty(4);
        h_frag.append("cookie", "session_token=1234".parse().unwrap());
        h_frag.append("cookie", "session_token=5678".parse().unwrap());
        assert!(matches!(
            single_plugin.on_request(&mut make_req("/api", h_frag)),
            Action::Status(Reason::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn from_config() {
        let config = PluginConfig {
            id: "resource_limit".into(),
            kind: "resource_limit".into(),
            config: json!({
                "max_uri_length": 8192,
                "max_headers_count": 32,
                "max_header_bytes": 32768,
                "max_single_header_bytes": 4096
            }),
        };
        let plugin = ResourceLimitPlugin::from_config(&config).unwrap();
        assert_eq!(plugin.limits.max_uri_length, 8192);
        assert_eq!(plugin.limits.max_single_header_bytes, 4096);

        let empty = PluginConfig {
            id: "resource_limit".into(),
            kind: "resource_limit".into(),
            config: json!({}),
        };
        assert!(ResourceLimitPlugin::from_config(&empty).is_err());
    }
}
