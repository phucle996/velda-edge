use http::header::{
    HeaderName, HeaderValue, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};

pub(super) const MAX_SECURITY_HEADERS: usize = 12;

static CONTENT_SECURITY_POLICY: HeaderName = HeaderName::from_static("content-security-policy");
static PERMISSIONS_POLICY: HeaderName = HeaderName::from_static("permissions-policy");
static CROSS_ORIGIN_OPENER_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-opener-policy");
static CROSS_ORIGIN_EMBEDDER_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-embedder-policy");
static CROSS_ORIGIN_RESOURCE_POLICY: HeaderName =
    HeaderName::from_static("cross-origin-resource-policy");
static X_PERMITTED_CROSS_DOMAIN_POLICIES: HeaderName =
    HeaderName::from_static("x-permitted-cross-domain-policies");
static X_XSS_PROTECTION: HeaderName = HeaderName::from_static("x-xss-protection");

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CompiledHeader {
    InlineRegister {
        name: HeaderName,
        len: u8,
        raw: [u8; 16],
    },
    StandardPointer {
        name: HeaderName,
        value: HeaderValue,
    },
}

impl Default for CompiledHeader {
    fn default() -> Self {
        CompiledHeader::InlineRegister {
            name: HeaderName::from_static("x-empty"),
            len: 0,
            raw: [0u8; 16],
        }
    }
}

#[inline]
fn compile_header_entry(name: HeaderName, val_str: &str) -> Option<CompiledHeader> {
    let trimmed = val_str.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() <= 16 {
        let mut raw = [0u8; 16];
        if let Some(dst) = raw.get_mut(..bytes.len()) {
            dst.copy_from_slice(bytes);
        }
        Some(CompiledHeader::InlineRegister {
            name,
            len: bytes.len() as u8,
            raw,
        })
    } else {
        HeaderValue::from_str(trimmed)
            .ok()
            .map(|value| CompiledHeader::StandardPointer { name, value })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HstsConfig {
    pub enable: bool,
    pub max_age_secs: u64,
    pub include_subdomains: bool,
    pub preload: bool,
}

impl Default for HstsConfig {
    fn default() -> Self {
        Self {
            enable: true,
            max_age_secs: 31_536_000,
            include_subdomains: true,
            preload: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityHeadersConfig {
    pub hsts: HstsConfig,
    pub frame_options: Option<String>,
    pub content_type_nosniff: bool,
    pub referrer_policy: Option<String>,
    pub csp: Option<String>,
    pub permissions_policy: Option<String>,
    pub cross_origin_opener_policy: Option<String>,
    pub cross_origin_embedder_policy: Option<String>,
    pub cross_origin_resource_policy: Option<String>,
    pub cross_domain_policies: Option<String>,
    pub xss_protection: Option<String>,
}

impl Default for SecurityHeadersConfig {
    fn default() -> Self {
        Self {
            hsts: HstsConfig::default(),
            frame_options: Some("DENY".to_string()),
            content_type_nosniff: true,
            referrer_policy: Some("strict-origin-when-cross-origin".to_string()),
            csp: None,
            permissions_policy: None,
            cross_origin_opener_policy: None,
            cross_origin_embedder_policy: None,
            cross_origin_resource_policy: None,
            cross_domain_policies: None,
            xss_protection: None,
        }
    }
}

impl SecurityHeadersConfig {
    pub(super) fn compile_headers(&self) -> (u8, [CompiledHeader; MAX_SECURITY_HEADERS]) {
        let mut count = 0usize;
        let mut array: [CompiledHeader; MAX_SECURITY_HEADERS] =
            std::array::from_fn(|_| CompiledHeader::default());

        let mut push_entry = |entry: CompiledHeader| {
            if let Some(slot) = array.get_mut(count) {
                *slot = entry;
                count += 1;
            }
        };

        if self.hsts.enable {
            let mut hsts_str = format!("max-age={}", self.hsts.max_age_secs);
            if self.hsts.include_subdomains {
                hsts_str.push_str("; includeSubDomains");
            }
            if self.hsts.preload {
                hsts_str.push_str("; preload");
            }

            if let Some(entry) = compile_header_entry(STRICT_TRANSPORT_SECURITY, &hsts_str) {
                push_entry(entry);
            }
        }

        if self.content_type_nosniff
            && let Some(entry) = compile_header_entry(X_CONTENT_TYPE_OPTIONS, "nosniff")
        {
            push_entry(entry);
        }

        let directives: [(&Option<String>, HeaderName, bool); 9] = [
            (&self.frame_options, X_FRAME_OPTIONS, true),
            (&self.referrer_policy, REFERRER_POLICY, true),
            (&self.csp, CONTENT_SECURITY_POLICY.clone(), true),
            (&self.permissions_policy, PERMISSIONS_POLICY.clone(), true),
            (
                &self.cross_origin_opener_policy,
                CROSS_ORIGIN_OPENER_POLICY.clone(),
                true,
            ),
            (
                &self.cross_origin_embedder_policy,
                CROSS_ORIGIN_EMBEDDER_POLICY.clone(),
                true,
            ),
            (
                &self.cross_origin_resource_policy,
                CROSS_ORIGIN_RESOURCE_POLICY.clone(),
                true,
            ),
            (
                &self.cross_domain_policies,
                X_PERMITTED_CROSS_DOMAIN_POLICIES.clone(),
                false,
            ),
            (&self.xss_protection, X_XSS_PROTECTION.clone(), true),
        ];

        for (raw_val, header_name, skip_none) in directives {
            let Some(val) = raw_val.as_deref() else {
                continue;
            };
            let trimmed = val.trim();
            if trimmed.is_empty() || (skip_none && trimmed.eq_ignore_ascii_case("none")) {
                continue;
            }
            if let Some(entry) = compile_header_entry(header_name, trimmed) {
                push_entry(entry);
            }
        }

        (count as u8, array)
    }
}
