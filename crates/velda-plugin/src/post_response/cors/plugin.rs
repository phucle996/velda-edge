use http::header::HeaderValue;
use http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS,
    ORIGIN, VARY,
};
use velda_core::{HeaderWorkspace, L7Response};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;
use crate::post_response::cors::origin::{CorsOriginPattern, is_valid_header_name};
use crate::post_response::cors::validation::validate_cors_response_config;

const FLAG_ALLOW_CREDENTIALS: u8 = 1 << 0;
const FLAG_REFLECT_ORIGIN: u8 = 1 << 1;

const ORIGIN_U64_LE: u64 = 0x0000_6e69_6769_726f;
const ASCII_LOWERCASE_MASK_6B: u64 = 0x0000_2020_2020_2020;

#[inline(always)]
fn is_token_origin_swar(token: &[u8]) -> bool {
    debug_assert_eq!(token.len(), 6);
    let mut buf = [0u8; 8];
    buf[..6].copy_from_slice(token);
    (u64::from_le_bytes(buf) | ASCII_LOWERCASE_MASK_6B) == ORIGIN_U64_LE
}

#[inline(always)]
fn vary_contains_origin_or_star(header_val: &[u8]) -> bool {
    for part in header_val.split(|&b| b == b',') {
        let token = part.trim_ascii();
        if token.len() == 6 {
            if is_token_origin_swar(token) {
                return true;
            }
        } else if token == b"*" {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorsConfig {
    pub allow_origins: Vec<CorsOriginPattern>,
    pub allow_credentials: bool,
    pub expose_headers: Vec<String>,
}

impl Default for CorsConfig {
    fn default() -> Self {
        Self {
            allow_origins: vec![CorsOriginPattern::Any],
            allow_credentials: false,
            expose_headers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
enum OriginMatcher {
    Any,
    SingleExact(Box<[u8]>),
    Multi(Box<[CorsOriginPattern]>),
}

#[derive(Debug, Clone)]
pub struct CorsResponsePlugin {
    id: String,
    matcher: OriginMatcher,
    flags: u8,
    expose_headers: Option<HeaderValue>,
}

impl CorsResponsePlugin {
    pub fn new(
        id: impl Into<String>,
        allow_origin: impl AsRef<str>,
        allow_credentials: bool,
    ) -> Result<Self, PluginError> {
        let pattern = CorsOriginPattern::parse(allow_origin.as_ref());
        Self::with_config(
            id,
            CorsConfig {
                allow_origins: vec![pattern],
                allow_credentials,
                expose_headers: Vec::new(),
            },
        )
    }

    pub fn with_config(id: impl Into<String>, config: CorsConfig) -> Result<Self, PluginError> {
        let plugin_id = id.into();
        if config.allow_origins.is_empty() {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': allow_origins cannot be empty"
            )));
        }

        if config.allow_credentials
            && config
                .allow_origins
                .iter()
                .any(CorsOriginPattern::is_wildcard_or_null)
        {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}': allow_credentials cannot be true with '*' or 'null' origin (RFC 6454 violation)"
            )));
        }

        for h in &config.expose_headers {
            if !is_valid_header_name(h) {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid header token '{h}' in expose_headers"
                )));
            }
            if config.allow_credentials && h.trim() == "*" {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': expose_headers cannot contain '*' when allow_credentials is true (W3C Fetch violation)"
                )));
            }
        }

        for pattern in &config.allow_origins {
            let is_ascii_valid = match pattern {
                CorsOriginPattern::Any => true,
                CorsOriginPattern::Exact(b) => b.iter().all(|&c| (0x21..=0x7e).contains(&c)),
                CorsOriginPattern::Subdomain { prefix, suffix } => {
                    prefix.iter().all(|&c| (0x21..=0x7e).contains(&c))
                        && suffix.iter().all(|&c| (0x21..=0x7e).contains(&c))
                }
            };
            if !is_ascii_valid {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}': allow_origins patterns must contain visible ASCII characters only"
                )));
            }
        }

        let expose_headers = if config.expose_headers.is_empty() {
            None
        } else {
            let joined = config.expose_headers.join(", ");
            let val = HeaderValue::from_str(&joined).map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{plugin_id}': invalid expose_headers value '{joined}': {e}"
                ))
            })?;
            Some(val)
        };

        let allow_all_origins = config
            .allow_origins
            .iter()
            .any(|p| matches!(p, CorsOriginPattern::Any));

        let mut flags = 0u8;
        if config.allow_credentials {
            flags |= FLAG_ALLOW_CREDENTIALS;
        }
        if config.allow_credentials || !allow_all_origins {
            flags |= FLAG_REFLECT_ORIGIN;
        }

        let matcher = if allow_all_origins {
            OriginMatcher::Any
        } else if config.allow_origins.len() == 1
            && let CorsOriginPattern::Exact(exact) = &config.allow_origins[0]
        {
            OriginMatcher::SingleExact(exact.clone().into_boxed_slice())
        } else {
            OriginMatcher::Multi(config.allow_origins.into_boxed_slice())
        };

        Ok(Self {
            id: plugin_id,
            matcher,
            flags,
            expose_headers,
        })
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = validate_cors_response_config(&config.id, &config.config)?;
        let allow_origins = cfg
            .allow_origins
            .iter()
            .map(|s| CorsOriginPattern::parse(s))
            .collect();

        Self::with_config(
            &config.id,
            CorsConfig {
                allow_origins,
                allow_credentials: cfg.allow_credentials,
                expose_headers: cfg.expose_headers,
            },
        )
    }

    #[inline(always)]
    fn is_origin_allowed(&self, origin: &HeaderValue) -> bool {
        match &self.matcher {
            OriginMatcher::Any => origin.to_str().is_ok(),
            OriginMatcher::SingleExact(expected) => {
                expected.eq_ignore_ascii_case(origin.as_bytes())
            }
            OriginMatcher::Multi(patterns) => {
                let bytes = origin.as_bytes();
                patterns.iter().any(|p| p.matches_bytes(bytes))
            }
        }
    }
}

impl PostResponsePlugin for CorsResponsePlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline]
    fn on_response(
        &self,
        _req_state: &velda_core::RequestState,
        _req_uri: &http::Uri,
        req_headers: &HeaderWorkspace,
        resp: &mut L7Response,
    ) {
        let allowed_origin = req_headers
            .get(ORIGIN)
            .filter(|val| self.is_origin_allowed(val));

        if (self.flags & FLAG_REFLECT_ORIGIN) != 0 {
            let mut vary_iter = resp.headers.get_all(VARY);
            match vary_iter.next() {
                None => {
                    resp.headers
                        .insert(VARY, HeaderValue::from_static("Origin"));
                }
                Some(first) => {
                    let has_origin = vary_contains_origin_or_star(first.as_bytes())
                        || vary_iter.any(|v| vary_contains_origin_or_star(v.as_bytes()));
                    if !has_origin {
                        resp.headers
                            .append(VARY, HeaderValue::from_static("Origin"));
                    }
                }
            }
        }

        let Some(origin_val) = allowed_origin else {
            return;
        };

        let allow_origin_val = if (self.flags & FLAG_REFLECT_ORIGIN) != 0 {
            origin_val.clone()
        } else {
            HeaderValue::from_static("*")
        };
        resp.headers
            .insert(ACCESS_CONTROL_ALLOW_ORIGIN, allow_origin_val);

        if (self.flags & FLAG_ALLOW_CREDENTIALS) != 0 {
            resp.headers.insert(
                ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
        }

        if let Some(ref expose_val) = self.expose_headers {
            resp.headers
                .insert(ACCESS_CONTROL_EXPOSE_HEADERS, expose_val.clone());
        }
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Write)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::StatusCode;

    #[test]
    fn vary_scanner() {
        assert!(is_token_origin_swar(b"Origin"));
        assert!(!is_token_origin_swar(b"origix"));
        assert!(vary_contains_origin_or_star(b"Accept-Encoding, Origin"));
        assert!(vary_contains_origin_or_star(b"Accept-Encoding, *"));
        assert!(!vary_contains_origin_or_star(
            b"Accept-Encoding, User-Agent"
        ));
    }

    #[test]
    fn cors_on_response() {
        assert!(CorsResponsePlugin::new("cors", "*", true).is_err());
        assert!(CorsResponsePlugin::new("cors", "null", true).is_err());

        let wildcard = CorsResponsePlugin::new("cors", "*", false).unwrap();
        let mut resp = L7Response::empty(StatusCode::OK);
        let mut req_headers = HeaderWorkspace::default();
        req_headers.insert(ORIGIN, HeaderValue::from_static("https://random.com"));
        let uri = http::Uri::from_static("/cors");
        wildcard.on_response(
            &velda_core::RequestState::default(),
            &uri,
            &req_headers,
            &mut resp,
        );
        assert_eq!(resp.headers.get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), "*");
        assert!(!resp.headers.contains_key(VARY));

        let cfg = PluginConfig {
            id: "cors".into(),
            kind: "cors".into(),
            config: serde_json::json!({
                "allow_origins": ["https://app.example.com", "https://*.partner.io"],
                "allow_credentials": true,
                "expose_headers": ["x-request-id", "x-total-count"]
            }),
        };
        let plugin = CorsResponsePlugin::from_config(&cfg).unwrap();

        let mut resp = L7Response::empty(StatusCode::OK);
        resp.headers
            .insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        let mut req_headers = HeaderWorkspace::default();
        req_headers.insert(
            ORIGIN,
            HeaderValue::from_static("https://portal.partner.io"),
        );
        plugin.on_response(
            &velda_core::RequestState::default(),
            &uri,
            &req_headers,
            &mut resp,
        );
        assert_eq!(
            resp.headers.get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "https://portal.partner.io"
        );
        assert_eq!(
            resp.headers.get(ACCESS_CONTROL_ALLOW_CREDENTIALS).unwrap(),
            "true"
        );
        assert_eq!(
            resp.headers.get(ACCESS_CONTROL_EXPOSE_HEADERS).unwrap(),
            "x-request-id, x-total-count"
        );
        let vary_vals: Vec<_> = resp
            .headers
            .get_all(VARY)
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(vary_vals, vec!["Accept-Encoding", "Origin"]);

        let mut disallowed_resp = L7Response::empty(StatusCode::OK);
        let mut bad_headers = HeaderWorkspace::default();
        bad_headers.insert(ORIGIN, HeaderValue::from_static("https://evil.com"));
        plugin.on_response(
            &velda_core::RequestState::default(),
            &uri,
            &bad_headers,
            &mut disallowed_resp,
        );
        assert!(
            !disallowed_resp
                .headers
                .contains_key(ACCESS_CONTROL_ALLOW_ORIGIN)
        );
        assert_eq!(disallowed_resp.headers.get(VARY).unwrap(), "Origin");
    }
}
