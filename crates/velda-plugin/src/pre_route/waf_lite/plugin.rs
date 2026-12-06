use velda_core::{Action, InternalStatus, L7Request};

use super::config::{MAX_BODY_SCAN_BYTES, WafLiteConfig};
use super::scanner::WafMatcher;
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::PreRoutePlugin;

pub struct WafLitePlugin {
    id: String,
    matcher: WafMatcher,
}

impl WafLitePlugin {
    pub fn try_new(id: impl Into<String>, patterns: Vec<String>) -> Result<Self, PluginError> {
        let matcher = WafMatcher::new(&patterns)?;
        Ok(Self {
            id: id.into(),
            matcher,
        })
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg: WafLiteConfig = serde_json::from_value(config.config.clone()).map_err(|e| {
            PluginError::Config(format!("Invalid waf_lite config for '{}': {e}", config.id))
        })?;

        Self::try_new(&config.id, cfg.patterns)
    }
}

impl PreRoutePlugin for WafLitePlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_request(&self, req: &mut L7Request) -> Action {
        if self.matcher.is_empty() {
            return Action::Continue;
        }

        if self.matcher.check_bytes(req.uri.path().as_bytes(), false) {
            return Action::Status(InternalStatus::WafBlocked);
        }
        if let Some(query) = req.uri.query()
            && self.matcher.check_bytes(query.as_bytes(), true)
        {
            return Action::Status(InternalStatus::WafBlocked);
        }

        if !req.body.is_empty() {
            let body_slice = req.body.as_slice();
            let cap = body_slice.len().min(MAX_BODY_SCAN_BYTES);
            if self.matcher.check_bytes(&body_slice[..cap], false) {
                return Action::Status(InternalStatus::WafBlocked);
            }
        }

        Action::Continue
    }

    fn capability(&self) -> PluginCapability {
        PluginCapability::new(AccessLevel::Read, AccessLevel::Read)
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

    fn make_req(uri: &str, body: Body) -> L7Request {
        L7Request::new(
            Method::GET,
            uri.parse::<Uri>().unwrap(),
            Version::HTTP_11,
            HeaderWorkspace::new(0),
            body,
        )
    }

    #[test]
    fn scan_request() {
        let plugin = WafLitePlugin::try_new(
            "waf_lite",
            vec!["../".into(), "union select".into(), "<script".into()],
        )
        .unwrap();

        for bad_uri in [
            "/static/../../etc/passwd",
            "/assets/%252e%252e%252fconfig.json",
            "/items?id=1+UNION%2F*evasion*%2FSELECT+1,2",
            "/search?q=%3Cscript%3Ealert(1)%3C/script%3E",
        ] {
            assert!(matches!(
                plugin.on_request(&mut make_req(bad_uri, Body::Empty)),
                Action::Status(InternalStatus::WafBlocked)
            ));
        }

        let mut body_hit = make_req("/api/login", Body::from_bytes(&b"<script>x</script>"[..]));
        assert!(matches!(
            plugin.on_request(&mut body_hit),
            Action::Status(InternalStatus::WafBlocked)
        ));

        let mut oversized = vec![b'a'; 40_000];
        oversized[35_000..35_007].copy_from_slice(b"<script");
        assert!(matches!(
            plugin.on_request(&mut make_req("/api/upload", Body::from_bytes(oversized))),
            Action::Continue
        ));

        assert!(matches!(
            plugin.on_request(&mut make_req("/api/clean?q=hello", Body::Empty)),
            Action::Continue
        ));

        let empty = WafLitePlugin::try_new("waf_empty", vec![]).unwrap();
        assert!(matches!(
            empty.on_request(&mut make_req("/../../etc/passwd", Body::Empty)),
            Action::Continue
        ));
    }

    #[test]
    fn from_config() {
        let cfg = PluginConfig {
            id: "waf_lite".into(),
            kind: "waf_lite".into(),
            config: json!({ "patterns": ["../", "union select", "<script"] }),
        };
        let plugin = WafLitePlugin::from_config(&cfg).unwrap();
        assert!(!plugin.matcher.is_empty());
        assert!(matches!(
            plugin.on_request(&mut make_req("/../../etc/passwd", Body::Empty)),
            Action::Status(InternalStatus::WafBlocked)
        ));
    }
}
