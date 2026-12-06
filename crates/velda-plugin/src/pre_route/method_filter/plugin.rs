use velda_core::lut::HttpMethod;
use velda_core::{Action, InternalStatus, L7Request};

use super::config::MethodFilterConfig;
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;

pub struct MethodFilterPlugin {
    id: String,
    allowed_mask: u16,
    custom_methods: Vec<String>,
}

impl MethodFilterPlugin {
    pub fn try_new(
        id: impl Into<String>,
        allowed_methods: Vec<String>,
    ) -> Result<Self, PluginError> {
        let id = id.into();
        if allowed_methods.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{id}': allowed_methods cannot be empty"
            )));
        }

        let mut allowed_mask: u16 = 0;
        let mut custom_methods: Vec<String> = Vec::new();

        for raw in allowed_methods {
            let upper = raw.trim().to_ascii_uppercase();
            if upper.is_empty() {
                return Err(PluginError::Config(format!(
                    "Plugin '{id}': allowed_methods cannot contain empty entries"
                )));
            }
            let method = HttpMethod::from_bytes(upper.as_bytes());
            if method != HttpMethod::Unknown {
                allowed_mask |= 1u16 << (method as u8);
            } else {
                custom_methods.push(upper);
            }
        }

        custom_methods.sort_unstable();
        custom_methods.dedup();

        Ok(Self {
            id,
            allowed_mask,
            custom_methods,
        })
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg: MethodFilterConfig =
            serde_json::from_value(config.config.clone()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid method_filter config for '{}': {e}",
                    config.id
                ))
            })?;

        Self::try_new(&config.id, cfg.allowed_methods)
    }
}

impl PreRoutePlugin for MethodFilterPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline]
    fn on_request(&self, req: &mut L7Request) -> Action {
        let method_id: u8 = match req.method {
            http::Method::GET => HttpMethod::Get as u8,
            http::Method::POST => HttpMethod::Post as u8,
            http::Method::PUT => HttpMethod::Put as u8,
            http::Method::DELETE => HttpMethod::Delete as u8,
            http::Method::HEAD => HttpMethod::Head as u8,
            http::Method::OPTIONS => HttpMethod::Options as u8,
            http::Method::PATCH => HttpMethod::Patch as u8,
            http::Method::CONNECT => HttpMethod::Connect as u8,
            http::Method::TRACE => HttpMethod::Trace as u8,
            _ => HttpMethod::Unknown as u8,
        };
        let bit = 1u16 << method_id;

        if (self.allowed_mask & bit) != 0 {
            return Action::Continue;
        }

        if method_id == 0 && !self.custom_methods.is_empty() {
            let raw = req.method.as_str();
            if self
                .custom_methods
                .iter()
                .any(|m| m.eq_ignore_ascii_case(raw))
            {
                return Action::Continue;
            }
        }

        Action::Status(InternalStatus::MethodNotAllowed)
    }

    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Read)
    }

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

    fn make_req(method: Method) -> L7Request {
        L7Request::new(
            method,
            Uri::from_static("/api/v1/resource"),
            Version::HTTP_11,
            HeaderWorkspace::new(0),
            Body::Empty,
        )
    }

    #[test]
    fn filter_method() {
        let plugin = MethodFilterPlugin::try_new(
            "method_filter",
            vec!["GET".into(), "POST".into(), "PROPFIND".into()],
        )
        .unwrap();

        for allowed in [
            Method::GET,
            Method::POST,
            Method::from_bytes(b"PROPFIND").unwrap(),
        ] {
            assert!(matches!(
                plugin.on_request(&mut make_req(allowed)),
                Action::Continue
            ));
        }

        for denied in [
            Method::DELETE,
            Method::TRACE,
            Method::from_bytes(b"MKCOL").unwrap(),
        ] {
            assert!(matches!(
                plugin.on_request(&mut make_req(denied)),
                Action::Status(InternalStatus::MethodNotAllowed)
            ));
        }
    }

    #[test]
    fn from_config() {
        let cfg = PluginConfig {
            id: "method_filter".into(),
            kind: "method_filter".into(),
            config: json!({ "allowed_methods": ["GET", "HEAD"] }),
        };
        let plugin = MethodFilterPlugin::from_config(&cfg).unwrap();
        assert!(matches!(
            plugin.on_request(&mut make_req(Method::HEAD)),
            Action::Continue
        ));
        assert!(matches!(
            plugin.on_request(&mut make_req(Method::POST)),
            Action::Status(InternalStatus::MethodNotAllowed)
        ));
    }
}
