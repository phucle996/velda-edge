use crate::config::PluginConfig;
use http::header::HeaderName;

use super::var::ResponseHeaderValueSpec;
use crate::error::PluginError;

pub(super) const OP_REMOVE: u8 = 1 << 0;
pub(super) const OP_STATIC_SET: u8 = 1 << 1;
pub(super) const OP_STATIC_ADD: u8 = 1 << 2;
pub(super) const OP_STATIC_SET_IF_MISSING: u8 = 1 << 3;
pub(super) const OP_DYNAMIC_SET: u8 = 1 << 4;
pub(super) const OP_DYNAMIC_ADD: u8 = 1 << 5;
pub(super) const OP_DYNAMIC_SET_IF_MISSING: u8 = 1 << 6;

pub(super) const OP_DYNAMIC_ANY: u8 = OP_DYNAMIC_SET | OP_DYNAMIC_ADD | OP_DYNAMIC_SET_IF_MISSING;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResponseHeaderMutationConfig {
    pub remove: Vec<HeaderName>,
    pub set: Vec<(HeaderName, ResponseHeaderValueSpec)>,
    pub add: Vec<(HeaderName, ResponseHeaderValueSpec)>,
    pub set_if_missing: Vec<(HeaderName, ResponseHeaderValueSpec)>,
}

impl ResponseHeaderMutationConfig {
    pub fn from_plugin_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg =
            super::validation::validate_response_header_mutation_config(&config.id, &config.config)
                .map_err(|e| {
                    PluginError::Config(format!(
                        "Invalid response_header_mutation configuration for '{}': {e}",
                        config.id
                    ))
                })?;

        let mut remove = Vec::with_capacity(cfg.remove_headers.len());
        for h in &cfg.remove_headers {
            let name = HeaderName::from_bytes(h.as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid remove header name '{h}' in plugin '{}': {e}",
                    config.id
                ))
            })?;
            remove.push(name);
        }

        let mut set = Vec::with_capacity(cfg.set_headers.len());
        for (k, v) in &cfg.set_headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid set header name '{k}' in plugin '{}': {e}",
                    config.id
                ))
            })?;
            let spec = ResponseHeaderValueSpec::parse(v)?;
            set.push((name, spec));
        }

        let mut add = Vec::with_capacity(cfg.append_headers.len());
        for (k, v) in &cfg.append_headers {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid append header name '{k}' in plugin '{}': {e}",
                    config.id
                ))
            })?;
            let spec = ResponseHeaderValueSpec::parse(v)?;
            add.push((name, spec));
        }

        let mut set_if_missing = Vec::with_capacity(cfg.set_if_missing.len());
        for (k, v) in &cfg.set_if_missing {
            let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid set_if_missing header name '{k}' in plugin '{}': {e}",
                    config.id
                ))
            })?;
            let spec = ResponseHeaderValueSpec::parse(v)?;
            set_if_missing.push((name, spec));
        }

        Ok(Self {
            remove,
            set,
            add,
            set_if_missing,
        })
    }
}
