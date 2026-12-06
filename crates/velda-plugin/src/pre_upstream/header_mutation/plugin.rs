use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, HeaderKey, L7Request};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;

const OP_REMOVE: u8 = 1 << 0;
const OP_SET: u8 = 1 << 1;
const OP_APPEND: u8 = 1 << 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderMutationConfig {
    pub remove: Vec<HeaderName>,
    pub set: Vec<(HeaderName, HeaderValue)>,
    pub append: Vec<(HeaderName, HeaderValue)>,
}

#[repr(C, align(64))]
#[derive(Debug, Clone)]
pub struct HeaderMutationPlugin {
    op_mask: u8,
    remove_keys: Box<[HeaderKey]>,
    sets: Box<[(HeaderKey, HeaderValue)]>,
    appends: Box<[(HeaderName, HeaderValue)]>,
    id: String,
}

impl HeaderMutationPlugin {
    pub fn new(id: impl Into<String>, config: HeaderMutationConfig) -> Self {
        let remove_keys: Box<[HeaderKey]> = config
            .remove
            .into_iter()
            .map(HeaderKey::from_name)
            .collect();

        let sets: Box<[(HeaderKey, HeaderValue)]> = config
            .set
            .into_iter()
            .map(|(name, val)| (HeaderKey::from_name(name), val))
            .collect();

        let appends: Box<[(HeaderName, HeaderValue)]> = config.append.into_boxed_slice();

        let mut op_mask = 0u8;
        if !remove_keys.is_empty() {
            op_mask |= OP_REMOVE;
        }
        if !sets.is_empty() {
            op_mask |= OP_SET;
        }
        if !appends.is_empty() {
            op_mask |= OP_APPEND;
        }

        Self {
            op_mask,
            remove_keys,
            sets,
            appends,
            id: id.into(),
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_header_mutation_config(&config.id, &config.config)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Invalid header_mutation configuration for '{}': {e}",
                    config.id
                ))
            })?;

        let mut remove = Vec::with_capacity(cfg.remove_headers.len());
        for s in &cfg.remove_headers {
            let name = HeaderName::from_bytes(s.as_bytes()).map_err(|e| {
                PluginError::Config(format!("Invalid remove header name '{s}': {e}"))
            })?;
            remove.push(name);
        }
        remove.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));

        let mut set = Vec::with_capacity(cfg.set_headers.len());
        for (k, v) in &cfg.set_headers {
            let name = HeaderName::from_bytes(k.as_bytes())
                .map_err(|e| PluginError::Config(format!("Invalid set header name '{k}': {e}")))?;
            let val = HeaderValue::from_str(v).map_err(|e| {
                PluginError::Config(format!("Invalid set header value for '{k}': {e}"))
            })?;
            set.push((name, val));
        }
        set.sort_unstable_by(|a, b| a.0.as_str().cmp(b.0.as_str()));

        let mut append = Vec::with_capacity(cfg.append_headers.len());
        for (k, v) in &cfg.append_headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                PluginError::Config(format!("Invalid append header name '{k}': {e}"))
            })?;
            let val = HeaderValue::from_str(v).map_err(|e| {
                PluginError::Config(format!("Invalid append header value for '{k}': {e}"))
            })?;
            append.push((name, val));
        }
        append.sort_unstable_by(|a, b| a.0.as_str().cmp(b.0.as_str()));

        Ok(Self::new(
            &config.id,
            HeaderMutationConfig {
                remove,
                set,
                append,
            },
        ))
    }
}

impl PreUpstreamPlugin for HeaderMutationPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        let mask = self.op_mask;
        if mask == 0 {
            return Action::Continue;
        }

        if (mask & OP_REMOVE) != 0 {
            for key in &self.remove_keys {
                if req.headers.contains_prehashed(key) {
                    req.headers.remove(&key.name);
                }
            }
        }

        if (mask & OP_SET) != 0 {
            for (key, val) in &self.sets {
                req.headers.insert_prehashed(key, val.clone());
            }
        }

        if (mask & OP_APPEND) != 0 {
            for (name, val) in &self.appends {
                req.headers.append(name.clone(), val.clone());
            }
        }

        Action::Continue
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Write)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP | SupportedProtocols::GRPC
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    #[test]
    fn mutate_headers() {
        let plugin = HeaderMutationPlugin::from_config(&PluginConfig {
            id: "hm".into(),
            kind: "header_mutation".into(),
            config: serde_json::json!({
                "remove_headers": ["x-sensitive", "x-request-id"],
                "set_headers": { "x-gateway": "velda-v2" },
                "append_headers": { "x-hop": "edge-2" }
            }),
        })
        .unwrap();

        let mut headers = HeaderWorkspace::new(8);
        headers.insert(
            HeaderName::from_static("x-sensitive"),
            HeaderValue::from_static("secret"),
        );
        headers.insert(http::header::TE, HeaderValue::from_static("trailers"));
        headers.append(
            HeaderName::from_static("x-gateway"),
            HeaderValue::from_static("old-1"),
        );
        headers.append(
            HeaderName::from_static("x-gateway"),
            HeaderValue::from_static("old-2"),
        );
        headers.append(
            HeaderName::from_static("x-hop"),
            HeaderValue::from_static("edge-1"),
        );

        let mut req = L7Request::new(
            Method::GET,
            Uri::from_static("/test"),
            Version::HTTP_11,
            headers,
            Body::Empty,
        );
        let mut target = 1;
        assert!(matches!(
            plugin.on_upstream_request(&mut req, &mut target),
            Action::Continue
        ));
        assert!(!req.headers.contains_key("x-sensitive"));
        assert!(!req.headers.contains_key("x-request-id"));
        assert_eq!(req.headers.get(http::header::TE).unwrap(), "trailers");
        let gw: Vec<_> = req.headers.get_all("x-gateway").collect();
        assert_eq!(gw, vec![&HeaderValue::from_static("velda-v2")]);
        let hops: Vec<_> = req.headers.get_all("x-hop").collect();
        assert_eq!(
            hops,
            vec![
                &HeaderValue::from_static("edge-1"),
                &HeaderValue::from_static("edge-2")
            ]
        );
    }
}
