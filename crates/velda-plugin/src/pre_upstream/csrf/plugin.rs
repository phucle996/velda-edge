use http::header::{COOKIE, HOST, ORIGIN, REFERER};
use http::{HeaderName, Method};
use velda_core::{Action, InternalStatus, L7Request};

use super::validation::{CsrfConfig, validate_csrf_config};
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_route::OriginPattern;
use crate::pre_upstream::PreUpstreamPlugin;
use crate::pre_upstream::hmac_auth::canonical::constant_time_eq;

static SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MethodMask(u16);

impl MethodMask {
    const GET: u16 = 1 << 0;
    const POST: u16 = 1 << 1;
    const PUT: u16 = 1 << 2;
    const DELETE: u16 = 1 << 3;
    const HEAD: u16 = 1 << 4;
    const OPTIONS: u16 = 1 << 5;
    const PATCH: u16 = 1 << 6;
    const TRACE: u16 = 1 << 7;
    const CONNECT: u16 = 1 << 8;
    const EXTENSION: u16 = 1 << 9;

    #[inline(always)]
    fn from_method(m: &Method) -> u16 {
        match *m {
            Method::GET => Self::GET,
            Method::POST => Self::POST,
            Method::PUT => Self::PUT,
            Method::DELETE => Self::DELETE,
            Method::HEAD => Self::HEAD,
            Method::OPTIONS => Self::OPTIONS,
            Method::PATCH => Self::PATCH,
            Method::TRACE => Self::TRACE,
            Method::CONNECT => Self::CONNECT,
            _ => Self::EXTENSION,
        }
    }

    #[inline(always)]
    fn parse_token(m: &str) -> u16 {
        let trimmed = m.trim();
        if trimmed.eq_ignore_ascii_case("GET") {
            Self::GET
        } else if trimmed.eq_ignore_ascii_case("POST") {
            Self::POST
        } else if trimmed.eq_ignore_ascii_case("PUT") {
            Self::PUT
        } else if trimmed.eq_ignore_ascii_case("DELETE") {
            Self::DELETE
        } else if trimmed.eq_ignore_ascii_case("HEAD") {
            Self::HEAD
        } else if trimmed.eq_ignore_ascii_case("OPTIONS") {
            Self::OPTIONS
        } else if trimmed.eq_ignore_ascii_case("PATCH") {
            Self::PATCH
        } else if trimmed.eq_ignore_ascii_case("TRACE") {
            Self::TRACE
        } else if trimmed.eq_ignore_ascii_case("CONNECT") {
            Self::CONNECT
        } else {
            Self::EXTENSION
        }
    }
}

#[inline]
fn extract_cookie_value<'a>(cookie_bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let mut offset = 0;
    while offset < cookie_bytes.len() {
        while offset < cookie_bytes.len()
            && (cookie_bytes[offset] == b' '
                || cookie_bytes[offset] == b'\t'
                || cookie_bytes[offset] == b';')
        {
            offset += 1;
        }

        if offset + prefix.len() <= cookie_bytes.len()
            && &cookie_bytes[offset..offset + prefix.len()] == prefix
        {
            let val_start = offset + prefix.len();
            let mut val_end = val_start;
            while val_end < cookie_bytes.len() && cookie_bytes[val_end] != b';' {
                val_end += 1;
            }
            return Some(cookie_bytes[val_start..val_end].trim_ascii());
        }

        while offset < cookie_bytes.len() && cookie_bytes[offset] != b';' {
            offset += 1;
        }
    }
    None
}

#[inline]
fn extract_referer_origin(referer: &str) -> Option<&str> {
    let scheme_end = referer.find("://")?;
    let scheme = &referer[..scheme_end];
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let after_scheme = &referer[scheme_end + 3..];
    let end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(&referer[..scheme_end + 3 + end])
}

#[derive(Debug, Clone)]
struct CompiledDoubleSubmit {
    header_name: HeaderName,
    cookie_prefix: Box<[u8]>,
}

#[derive(Debug, Clone)]
pub struct CsrfPlugin {
    id: String,
    allow_same_site: bool,
    enforce_origin: bool,
    safe_methods_mask: u16,
    trusted_origins: Box<[OriginPattern]>,
    double_submit: Option<CompiledDoubleSubmit>,
}

impl CsrfPlugin {
    pub fn new(id: impl Into<String>, config: CsrfConfig) -> Result<Self, PluginError> {
        let mut safe_methods_mask = 0u16;
        for m in &config.safe_methods {
            safe_methods_mask |= MethodMask::parse_token(m.trim());
        }

        let trusted_origins: Vec<OriginPattern> = config
            .trusted_origins
            .iter()
            .map(|s| OriginPattern::parse(s))
            .collect();

        let double_submit = if let Some(ds) = &config.double_submit {
            let trimmed_hdr = ds.header_name.trim();
            let header_name = HeaderName::from_bytes(trimmed_hdr.as_bytes()).map_err(|e| {
                PluginError::Config(format!("Invalid CSRF header_name '{trimmed_hdr}': {e}"))
            })?;
            let trimmed_cookie = ds.cookie_name.trim();
            let mut prefix = Vec::with_capacity(trimmed_cookie.len() + 1);
            prefix.extend_from_slice(trimmed_cookie.as_bytes());
            prefix.push(b'=');
            Some(CompiledDoubleSubmit {
                header_name,
                cookie_prefix: prefix.into_boxed_slice(),
            })
        } else {
            None
        };

        Ok(Self {
            id: id.into(),
            allow_same_site: config.allow_same_site,
            enforce_origin: config.enforce_origin,
            safe_methods_mask,
            trusted_origins: trusted_origins.into_boxed_slice(),
            double_submit,
        })
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = validate_csrf_config(&config.id, &config.config).map_err(|e| {
            PluginError::Config(format!(
                "Invalid csrf configuration for '{}': {e}",
                config.id
            ))
        })?;
        Self::new(&config.id, cfg)
    }

    #[inline]
    fn matches_trusted(&self, origin: &str) -> bool {
        self.trusted_origins.iter().any(|p| p.matches(origin))
    }

    #[cold]
    #[inline(never)]
    fn verify_legacy_origin_fallback(&self, req: &L7Request) -> bool {
        if let Some(orig_val) = req.headers.get(ORIGIN) {
            let Some(orig) = orig_val.to_str().ok().map(str::trim) else {
                return false;
            };
            return Self::matches_request_host(req, orig) || self.matches_trusted(orig);
        }

        if let Some(ref_val) = req.headers.get(REFERER) {
            let Some(orig) = ref_val
                .to_str()
                .ok()
                .and_then(|s| extract_referer_origin(s.trim()))
            else {
                return false;
            };
            return Self::matches_request_host(req, orig) || self.matches_trusted(orig);
        }

        req.headers.get(COOKIE).is_none()
    }

    #[inline(never)]
    fn matches_request_host(req: &L7Request, origin: &str) -> bool {
        let host_part = if let Some(h) = origin.strip_prefix("https://") {
            h
        } else if let Some(h) = origin.strip_prefix("http://") {
            h
        } else {
            return false;
        };

        let req_host = req
            .headers
            .get(HOST)
            .and_then(|h| h.to_str().ok())
            .or_else(|| req.uri.authority().map(|a| a.as_str()));

        req_host.is_some_and(|host| !host.is_empty() && host_part.eq_ignore_ascii_case(host))
    }

    #[cold]
    #[inline(never)]
    fn verify_double_submit(ds: &CompiledDoubleSubmit, req: &L7Request) -> bool {
        let Some(hdr_tok) = req
            .headers
            .get(&ds.header_name)
            .map(|v| v.as_bytes().trim_ascii())
            .filter(|b| !b.is_empty())
        else {
            return false;
        };

        for cookie_hdr in req.headers.get_all(COOKIE) {
            if let Some(cookie_tok) = extract_cookie_value(cookie_hdr.as_bytes(), &ds.cookie_prefix)
                && !cookie_tok.is_empty()
                && constant_time_eq(cookie_tok, hdr_tok)
            {
                return true;
            }
        }
        false
    }
}

impl PreUpstreamPlugin for CsrfPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        if (self.safe_methods_mask & MethodMask::from_method(&req.method)) != 0 {
            return Action::Continue;
        }

        if let Some(site_val) = req.headers.get(&SEC_FETCH_SITE) {
            let Ok(site) = site_val.to_str() else {
                return Action::Status(InternalStatus::Forbidden);
            };
            let site_trimmed = site.trim();
            let allowed_fetch = if site_trimmed.eq_ignore_ascii_case("same-origin")
                || site_trimmed.eq_ignore_ascii_case("none")
                || (self.allow_same_site && site_trimmed.eq_ignore_ascii_case("same-site"))
            {
                true
            } else {
                req.headers
                    .get(ORIGIN)
                    .and_then(|o| o.to_str().ok())
                    .is_some_and(|orig| self.matches_trusted(orig.trim()))
            };

            if !allowed_fetch {
                return Action::Status(InternalStatus::Forbidden);
            }
        } else if self.enforce_origin && !self.verify_legacy_origin_fallback(req) {
            return Action::Status(InternalStatus::Forbidden);
        }

        if let Some(ds) = &self.double_submit
            && !Self::verify_double_submit(ds, req)
        {
            return Action::Status(InternalStatus::Forbidden);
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
    use http::{HeaderValue, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    fn build_req(method: Method, uri: &str, headers: HeaderWorkspace) -> L7Request {
        L7Request::new(
            method,
            uri.parse::<Uri>().unwrap(),
            Version::HTTP_11,
            headers,
            Body::Empty,
        )
    }

    fn modern_cfg(allow_same_site: bool) -> CsrfConfig {
        CsrfConfig {
            safe_methods: vec!["GET".into(), "HEAD".into(), "OPTIONS".into()],
            trusted_origins: vec!["https://partner.example.com".into()],
            allow_same_site,
            enforce_origin: true,
            double_submit: None,
        }
    }

    #[test]
    fn check_csrf() {
        let plugin = CsrfPlugin::new("csrf_modern", modern_cfg(false)).unwrap();
        let mut target = 0;

        let mut safe = build_req(Method::GET, "/api/data", HeaderWorkspace::empty(2));
        assert!(matches!(
            plugin.on_upstream_request(&mut safe, &mut target),
            Action::Continue
        ));

        let mut same_origin = HeaderWorkspace::empty(4);
        same_origin.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        let mut r_ok = build_req(Method::POST, "/api/pay", same_origin);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_ok, &mut target),
            Action::Continue
        ));

        let mut cross_evil = HeaderWorkspace::empty(4);
        cross_evil.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        cross_evil.insert(ORIGIN, HeaderValue::from_static("https://evil.com"));
        let mut r_evil = build_req(Method::POST, "/api/pay", cross_evil);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_evil, &mut target),
            Action::Status(InternalStatus::Forbidden)
        ));

        let mut trusted = HeaderWorkspace::empty(4);
        trusted.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        trusted.insert(
            ORIGIN,
            HeaderValue::from_static("https://partner.example.com"),
        );
        let mut r_partner = build_req(Method::POST, "/api/webhook", trusted);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_partner, &mut target),
            Action::Continue
        ));

        let mut h2_orig = HeaderWorkspace::empty(4);
        h2_orig.insert(ORIGIN, HeaderValue::from_static("https://app.example.com"));
        let mut r_h2 = build_req(Method::POST, "https://app.example.com/submit", h2_orig);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_h2, &mut target),
            Action::Continue
        ));

        let mut spoof_ref = HeaderWorkspace::empty(4);
        spoof_ref.insert(HOST, HeaderValue::from_static("app.example.com"));
        spoof_ref.insert(
            REFERER,
            HeaderValue::from_static("https://evil.com@app.example.com/"),
        );
        let mut r_spoof = build_req(Method::POST, "/submit", spoof_ref);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_spoof, &mut target),
            Action::Status(InternalStatus::Forbidden)
        ));

        let mut cookie_only = HeaderWorkspace::empty(2);
        cookie_only.insert(COOKIE, HeaderValue::from_static("sid=xyz"));
        let mut r_cookie = build_req(Method::POST, "/submit", cookie_only);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_cookie, &mut target),
            Action::Status(InternalStatus::Forbidden)
        ));
    }

    #[test]
    fn verify_double_submit() {
        let plugin = CsrfPlugin::from_config(&PluginConfig {
            id: "csrf".into(),
            kind: "csrf".into(),
            config: serde_json::json!({
                "safe_methods": ["GET", "HEAD"],
                "trusted_origins": [],
                "allow_same_site": false,
                "enforce_origin": true,
                "double_submit": {
                    "cookie_name": "XSRF-TOKEN",
                    "header_name": "X-XSRF-TOKEN"
                }
            }),
        })
        .unwrap();
        let mut target = 0;

        let mut h = HeaderWorkspace::empty(6);
        h.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        h.append(COOKIE, HeaderValue::from_static("session=user_01"));
        h.append(COOKIE, HeaderValue::from_static("XSRF-TOKEN=valid_tok_123"));
        h.insert("X-XSRF-TOKEN", HeaderValue::from_static("valid_tok_123"));
        let mut r_ok = build_req(Method::POST, "/legacy/action", h);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_ok, &mut target),
            Action::Continue
        ));

        let mut h_bad = HeaderWorkspace::empty(4);
        h_bad.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        h_bad.insert(COOKIE, HeaderValue::from_static("XSRF-TOKEN=valid_tok_123"));
        h_bad.insert("X-XSRF-TOKEN", HeaderValue::from_static("wrong_tok"));
        let mut r_bad = build_req(Method::POST, "/legacy/action", h_bad);
        assert!(matches!(
            plugin.on_upstream_request(&mut r_bad, &mut target),
            Action::Status(InternalStatus::Forbidden)
        ));
    }
}
