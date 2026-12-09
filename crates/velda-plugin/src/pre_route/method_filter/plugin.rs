use velda_core::lut::HttpMethod;
use velda_core::{Action, L7Request, Reason};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;

pub struct MethodFilterPlugin {
    id: String,
    allowed_mask: u32,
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

        let mut allowed_mask: u32 = 0;

        for raw in allowed_methods {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(PluginError::Config(format!(
                    "Plugin '{id}': allowed_methods cannot contain empty entries"
                )));
            }
            let method = HttpMethod::from_str_ascii_case(trimmed);
            if method == HttpMethod::Unknown {
                return Err(PluginError::Config(format!(
                    "Plugin '{id}': unsupported HTTP method '{raw}'"
                )));
            }
            allowed_mask |= 1u32 << (method as u8);
        }

        Ok(Self { id, allowed_mask })
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_method_filter_config(&config.id, &config.config)?;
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
        if (self.allowed_mask & (1u32 << (req.method as u8))) != 0 {
            return Action::Continue;
        }
        Action::Status(Reason::MethodNotAllowed)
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
                Action::Status(Reason::MethodNotAllowed)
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
            Action::Status(Reason::MethodNotAllowed)
        ));
    }
}
