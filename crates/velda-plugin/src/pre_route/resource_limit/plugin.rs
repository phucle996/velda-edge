use crate::config::PluginConfig;
use http::header::HeaderName;
use velda_core::{Action, InternalStatus, L7Request};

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
    pub id: String,
    pub limits: ResourceLimits,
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
            return Action::Status(InternalStatus::UriTooLong);
        }

        let header_count = req.headers.len();
        if header_count > self.limits.max_headers_count {
            return Action::Status(InternalStatus::HeaderFieldsTooLarge);
        }

        let mut prev_name: Option<&HeaderName> = None;
        let mut current_key_val_bytes = 0usize;
        let mut max_single_header_seen = 0usize;
        let mut total_header_bytes = 0usize;

        for (name, val) in &req.headers {
            let name_len = name.as_str().len();
            let val_len = val.as_bytes().len();

            total_header_bytes += name_len + val_len + 4;

            max_single_header_seen = max_single_header_seen.max(name_len);

            if prev_name == Some(name) {
                current_key_val_bytes += val_len + 2;
            } else {
                prev_name = Some(name);
                current_key_val_bytes = val_len;
            }
            max_single_header_seen = max_single_header_seen.max(current_key_val_bytes);
        }

        if (max_single_header_seen > self.limits.max_single_header_bytes)
            | (total_header_bytes > self.limits.max_header_bytes)
        {
            return Action::Status(InternalStatus::HeaderFieldsTooLarge);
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

    fn build_test_request(path_and_query: &str, headers: HeaderWorkspace) -> L7Request {
        L7Request::new(
            Method::GET,
            path_and_query.parse::<Uri>().unwrap(),
            Version::HTTP_11,
            headers,
            Body::Empty,
        )
    }

    #[test]
    fn test_normal_request_within_limits_passes() {
        let plugin = ResourceLimitPlugin::new("resource_limit", ResourceLimits::default());
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert("accept", "application/json".parse().unwrap());
        headers.insert("user-agent", "Mozilla/5.0".parse().unwrap());

        let mut req = build_test_request("/api/v1/users?page=1&limit=20", headers);
        let action = plugin.on_request(&mut req);

        assert!(matches!(action, Action::Continue));
    }

    #[test]
    fn test_uri_too_long_returns_414_with_cpdos_defense() {
        let limits = ResourceLimits {
            max_uri_length: 30,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut req = build_test_request(
            "/api/v1/orders?filter_date=2026-10-19",
            HeaderWorkspace::empty(4),
        );
        let action = plugin.on_request(&mut req);
        assert!(matches!(action, Action::Status(InternalStatus::UriTooLong)));
    }

    #[test]
    fn test_absolute_form_uri_authority_overflow_returns_414() {
        let limits = ResourceLimits {
            max_uri_length: 50,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut req = build_test_request(
            "http://very-long-gateway-domain-name-exceeding-limit.example.com/api",
            HeaderWorkspace::empty(4),
        );
        let action = plugin.on_request(&mut req);
        assert!(matches!(action, Action::Status(InternalStatus::UriTooLong)));
    }

    #[test]
    fn test_headers_count_exceeded_returns_431() {
        let limits = ResourceLimits {
            max_headers_count: 2,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut headers = HeaderWorkspace::empty(4);
        headers.insert("h1", "v1".parse().unwrap());
        headers.insert("h2", "v2".parse().unwrap());
        headers.insert("h3", "v3".parse().unwrap());

        let mut req = build_test_request("/api/test", headers);
        let action = plugin.on_request(&mut req);
        assert!(matches!(
            action,
            Action::Status(InternalStatus::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn test_total_header_bytes_exceeded_returns_431() {
        let limits = ResourceLimits {
            max_header_bytes: 40,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut headers = HeaderWorkspace::empty(4);
        headers.insert("x-custom-h1", "01234567890123456789".parse().unwrap());
        headers.insert("x-custom-h2", "01234567890123456789".parse().unwrap());

        let mut req = build_test_request("/api/test", headers);
        let action = plugin.on_request(&mut req);
        assert!(matches!(
            action,
            Action::Status(InternalStatus::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn test_single_header_bytes_exceeded_returns_431() {
        let limits = ResourceLimits {
            max_single_header_bytes: 20,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(
            "x-large-cookie",
            "session_id=123456789012345".parse().unwrap(),
        );

        let mut req = build_test_request("/api/test", headers);
        let action = plugin.on_request(&mut req);
        assert!(matches!(
            action,
            Action::Status(InternalStatus::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn test_header_name_bombing_defense_returns_431() {
        let limits = ResourceLimits {
            max_single_header_bytes: 30,
            max_header_bytes: 1024,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut headers = HeaderWorkspace::empty(4);
        let long_name = "x-an-extremely-long-header-name-bomb";
        headers.insert(
            HeaderName::from_bytes(long_name.as_bytes()).unwrap(),
            "1".parse().unwrap(),
        );

        let mut req = build_test_request("/api/test", headers);
        let action = plugin.on_request(&mut req);
        assert!(matches!(
            action,
            Action::Status(InternalStatus::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn test_multi_value_header_fragmentation_bypass_returns_431() {
        let limits = ResourceLimits {
            max_single_header_bytes: 30,
            max_header_bytes: 1024,
            ..Default::default()
        };
        let plugin = ResourceLimitPlugin::new("resource_limit", limits);

        let mut headers = HeaderWorkspace::empty(4);
        headers.append("cookie", "session_token=1234".parse().unwrap());
        headers.append("cookie", "session_token=5678".parse().unwrap());

        let mut req = build_test_request("/api/test", headers);
        let action = plugin.on_request(&mut req);
        assert!(matches!(
            action,
            Action::Status(InternalStatus::HeaderFieldsTooLarge)
        ));
    }

    #[test]
    fn test_from_config_custom_and_defaults() {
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

        let plugin = ResourceLimitPlugin::from_config(&config).expect("valid config");
        assert_eq!(plugin.id, "resource_limit");
        assert_eq!(plugin.limits.max_uri_length, 8192);
        assert_eq!(plugin.limits.max_headers_count, 32);
        assert_eq!(plugin.limits.max_header_bytes, 32768);
        assert_eq!(plugin.limits.max_single_header_bytes, 4096);

        let empty_config = PluginConfig {
            id: "resource_limit".into(),
            kind: "resource_limit".into(),
            config: json!({}),
        };
        assert!(ResourceLimitPlugin::from_config(&empty_config).is_err());
    }
}
