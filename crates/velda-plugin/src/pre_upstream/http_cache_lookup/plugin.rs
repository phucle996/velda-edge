use std::sync::Arc;
use std::time::Duration;

use http::{HeaderValue, Method};
use velda_core::lut::HttpMethod;
use velda_core::memory::header::HeaderKey;
use velda_core::{Action, Body, HeaderWorkspace, L7Request, L7Response};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::http_cache::{
    CompiledKeyHeader, HttpCacheRegistry, HttpCacheStorage, LookupOutcome, compile_key_headers,
};
use crate::post_response::response_compression::CompressionAlgorithm;
use crate::pre_upstream::PreUpstreamPlugin;

const KEY_AUTHORIZATION: HeaderKey = HeaderKey::from_static("authorization");
const KEY_ACCEPT_ENCODING: HeaderKey = HeaderKey::from_static("accept-encoding");
const KEY_AGE: HeaderKey = HeaderKey::from_static("age");
const KEY_CONTENT_TYPE: HeaderKey = HeaderKey::from_static("content-type");
const KEY_CONTENT_LENGTH: HeaderKey = HeaderKey::from_static("content-length");
const KEY_CONTENT_ENCODING: HeaderKey = HeaderKey::from_static("content-encoding");
const KEY_VARY: HeaderKey = HeaderKey::from_static("vary");
const KEY_X_CACHE: HeaderKey = HeaderKey::from_static("x-cache");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCacheLookupConfig {
    pub zone: String,
    pub cacheable_methods: Vec<Method>,
    pub bypass_authenticated_requests: bool,
    pub key_headers: Vec<String>,
    pub preferred_encodings: Vec<CompressionAlgorithm>,
    pub max_memory_mb: usize,
    pub default_ttl_secs: u64,
}

impl Default for HttpCacheLookupConfig {
    fn default() -> Self {
        Self {
            zone: "default".to_string(),
            cacheable_methods: vec![Method::GET, Method::HEAD],
            bypass_authenticated_requests: true,
            key_headers: Vec::new(),
            preferred_encodings: vec![
                CompressionAlgorithm::Zstd,
                CompressionAlgorithm::Brotli,
                CompressionAlgorithm::Gzip,
            ],
            max_memory_mb: 256,
            default_ttl_secs: 300,
        }
    }
}

pub struct HttpCacheLookupPlugin {
    id: String,
    bypass_authenticated_requests: bool,
    storage: Arc<HttpCacheStorage>,
    method_mask: u32,
    compiled_key_headers: Box<[CompiledKeyHeader]>,
    preferred_encodings: Box<[CompressionAlgorithm]>,
    auth_in_key: bool,
}

impl std::fmt::Debug for HttpCacheLookupPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpCacheLookupPlugin")
            .field("id", &self.id)
            .field("storage", &self.storage.name)
            .finish()
    }
}

impl HttpCacheLookupPlugin {
    pub fn new(id: impl Into<String>, config: HttpCacheLookupConfig) -> Self {
        let max_bytes = config.max_memory_mb.max(1) * 1024 * 1024;
        let default_ttl = Duration::from_secs(config.default_ttl_secs.max(1));
        let storage =
            HttpCacheRegistry::global().get_or_create(&config.zone, max_bytes, default_ttl);
        Self::with_storage(id, config, storage)
    }

    pub fn with_storage(
        id: impl Into<String>,
        config: HttpCacheLookupConfig,
        storage: Arc<HttpCacheStorage>,
    ) -> Self {
        let mut method_mask = 0u32;
        for m in &config.cacheable_methods {
            let hm = HttpMethod::from_http_method(m);
            if hm != HttpMethod::Unknown {
                method_mask |= 1u32 << (hm as u8);
            }
        }
        let compiled_key_headers = compile_key_headers(&config.key_headers)
            .unwrap_or_else(|_| Vec::new().into_boxed_slice());
        let auth_in_key = compiled_key_headers
            .iter()
            .any(|h| &*h.canonical_name == "authorization");
        let preferred_encodings = config.preferred_encodings.into_boxed_slice();

        Self {
            id: id.into(),
            bypass_authenticated_requests: config.bypass_authenticated_requests,
            storage,
            method_mask,
            compiled_key_headers,
            preferred_encodings,
            auth_in_key,
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_http_cache_lookup_config(&config.id, &config.config)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Invalid http_cache_lookup configuration for '{}': {e}",
                    config.id
                ))
            })?;

        let mut cacheable_methods = Vec::with_capacity(cfg.cacheable_methods.len());
        for m_str in &cfg.cacheable_methods {
            let method = Method::from_bytes(m_str.trim().as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid cacheable method '{m_str}' in plugin '{}': {e}",
                    config.id
                ))
            })?;
            cacheable_methods.push(method);
        }

        let mut preferred_encodings = Vec::with_capacity(cfg.preferred_encodings.len());
        for enc in &cfg.preferred_encodings {
            let algo = super::validation::parse_cache_encoding_token(enc).ok_or_else(|| {
                PluginError::Config(format!(
                    "Invalid encoding '{enc}' in plugin '{}'",
                    config.id
                ))
            })?;
            preferred_encodings.push(algo);
        }

        let _compiled = compile_key_headers(&cfg.key_headers).map_err(|e| {
            PluginError::Config(format!(
                "Invalid key_headers in plugin '{}': {e}",
                config.id
            ))
        })?;

        let parsed_cfg = HttpCacheLookupConfig {
            zone: cfg.zone,
            cacheable_methods,
            bypass_authenticated_requests: cfg.bypass_authenticated_requests,
            key_headers: cfg.key_headers,
            preferred_encodings,
            max_memory_mb: cfg.max_memory_mb,
            default_ttl_secs: cfg.default_ttl_secs,
        };

        Ok(Self::new(&config.id, parsed_cfg))
    }
}

impl PreUpstreamPlugin for HttpCacheLookupPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        if (self.method_mask & (1u32 << (req.state.method as u8))) == 0 {
            return Action::Continue;
        }

        if let Some(req_cc) = req
            .headers
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            && (req_cc.to_ascii_lowercase().contains("no-store")
                || req_cc.to_ascii_lowercase().contains("no-cache"))
        {
            return Action::Continue;
        }

        let has_auth = req.headers.contains_prehashed(&KEY_AUTHORIZATION)
            || req.headers.contains_key(http::header::COOKIE);
        let bypass_auth = has_auth && self.bypass_authenticated_requests && !self.auth_in_key;

        let key_hash = self.storage.route_key_hash(
            &req.state,
            &req.uri,
            &req.headers,
            &self.compiled_key_headers,
        );
        let accept_encoding = req.headers.get_prehashed(&KEY_ACCEPT_ENCODING);

        match self.storage.lookup_variant(
            key_hash,
            accept_encoding,
            &self.preferred_encodings,
            bypass_auth,
        ) {
            LookupOutcome::Hit {
                status,
                payload,
                content_type,
                encoding,
                age_secs,
                has_variants,
            } => {
                let mut resp_headers = HeaderWorkspace::new(8);
                if let Some(ct) = content_type {
                    resp_headers.insert_prehashed(&KEY_CONTENT_TYPE, ct);
                }
                resp_headers
                    .insert_prehashed(&KEY_CONTENT_LENGTH, HeaderValue::from(payload.len()));
                resp_headers.insert_prehashed(&KEY_AGE, HeaderValue::from(age_secs));
                resp_headers.insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("HIT"));
                if let Some(enc) = encoding {
                    resp_headers.insert_prehashed(&KEY_CONTENT_ENCODING, enc);
                    resp_headers
                        .insert_prehashed(&KEY_VARY, HeaderValue::from_static("Accept-Encoding"));
                } else if has_variants || !self.preferred_encodings.is_empty() {
                    resp_headers
                        .insert_prehashed(&KEY_VARY, HeaderValue::from_static("Accept-Encoding"));
                }

                Action::Respond(L7Response::new(
                    status,
                    req.version,
                    resp_headers,
                    Body::Bytes(payload),
                ))
            }
            LookupOutcome::AuthBypass | LookupOutcome::Miss => Action::Continue,
        }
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
    use crate::http_cache::{CompressedVariants, StoreBytesParams, X_CACHE};
    use crate::post_response::PostResponsePlugin;
    use crate::post_response::http_cache_store::{HttpCacheStoreConfig, HttpCacheStorePlugin};
    use bytes::Bytes;
    use http::{StatusCode, Uri, Version};

    fn make_req(route_id: u16, method: Method, headers: Vec<(&str, &str)>) -> L7Request {
        let mut ws = HeaderWorkspace::new(8);
        for (k, v) in headers {
            ws.insert(k, HeaderValue::from_str(v).unwrap());
        }
        let mut req = L7Request::new(
            method,
            Uri::from_static("/ignored"),
            Version::HTTP_11,
            ws,
            Body::Empty,
        );
        req.state.set_route(route_id);
        req
    }

    #[test]
    fn validate_config() {
        let valid = PluginConfig {
            id: "http_cache_lookup".into(),
            kind: "http_cache_lookup".into(),
            config: serde_json::json!({
                "zone": "api_cache",
                "cacheable_methods": ["GET"],
                "bypass_authenticated_requests": false,
                "key_headers": [],
                "preferred_encodings": ["gzip", "br"],
                "max_memory_mb": 64,
                "default_ttl_secs": 300
            }),
        };
        let plugin = HttpCacheLookupPlugin::from_config(&valid).unwrap();
        assert_eq!(
            &*plugin.preferred_encodings,
            &[CompressionAlgorithm::Gzip, CompressionAlgorithm::Brotli]
        );

        for bad in [
            serde_json::json!({ "zone": "api_cache", "cacheable_methods": ["GET"], "bypass_authenticated_requests": true, "key_headers": [], "preferred_encodings": [], "max_memory_mb": 64, "default_ttl_secs": 300 }),
            serde_json::json!({ "zone": "api_cache", "cacheable_methods": ["GET"], "bypass_authenticated_requests": true, "key_headers": [], "preferred_encodings": ["br", "brotli"], "max_memory_mb": 64, "default_ttl_secs": 300 }),
            serde_json::json!({ "zone": "api_cache", "cacheable_methods": ["GET"], "bypass_authenticated_requests": true, "key_headers": [], "preferred_encodings": ["deflate"], "max_memory_mb": 64, "default_ttl_secs": 300 }),
            serde_json::json!({ "zone": "api_cache", "cacheable_methods": ["GET"], "bypass_authenticated_requests": true, "key_headers": [], "preferred_encodings": ["zstd"], "max_memory_mb": crate::http_cache::max_cache_memory_mb() + 1, "default_ttl_secs": 300 }),
            serde_json::json!({ "zone": "api_cache", "cacheable_methods": ["GET"], "bypass_authenticated_requests": true, "key_headers": [], "preferred_encodings": ["zstd"], "max_memory_mb": 64, "default_ttl_secs": 300, "extra": true }),
        ] {
            assert!(
                HttpCacheLookupPlugin::from_config(&PluginConfig {
                    id: "http_cache_lookup".into(),
                    kind: "http_cache_lookup".into(),
                    config: bad,
                })
                .is_err()
            );
        }

        let half_ceil = (crate::http_cache::max_cache_memory_mb() / 2) + 1;
        let zone_a = PluginConfig {
            id: "http_cache_lookup".into(),
            kind: "http_cache_lookup".into(),
            config: serde_json::json!({
                "zone": "zone_a",
                "cacheable_methods": ["GET"],
                "bypass_authenticated_requests": true,
                "key_headers": [],
                "preferred_encodings": ["zstd"],
                "max_memory_mb": half_ceil,
                "default_ttl_secs": 300
            }),
        };
        let zone_b = PluginConfig {
            id: "http_cache_store".into(),
            kind: "http_cache_store".into(),
            config: serde_json::json!({
                "zone": "zone_b",
                "cacheable_status": [200],
                "max_payload_bytes": 1048576,
                "default_ttl_secs": 300,
                "respect_cache_control": true,
                "bypass_authenticated_requests": true,
                "key_headers": [],
                "async_precompression": true,
                "max_memory_mb": half_ceil
            }),
        };
        assert!(crate::validate_plugin_dependencies(&[zone_a, zone_b]).is_err());
    }

    #[test]
    fn lookup_cache() {
        velda_core::clock::init_clock();
        let storage = Arc::new(HttpCacheStorage::new(
            "test_two_phase",
            4 * 1024 * 1024,
            Duration::from_secs(60),
        ));
        let lookup = HttpCacheLookupPlugin::with_storage(
            "lookup",
            HttpCacheLookupConfig {
                zone: "test_two_phase".into(),
                cacheable_methods: vec![Method::GET],
                bypass_authenticated_requests: true,
                key_headers: vec!["x-tenant-id".into()],
                preferred_encodings: vec![CompressionAlgorithm::Gzip, CompressionAlgorithm::Brotli],
                max_memory_mb: 4,
                default_ttl_secs: 60,
            },
            Arc::clone(&storage),
        );
        let store = HttpCacheStorePlugin::with_storage(
            "store",
            HttpCacheStoreConfig {
                zone: "test_two_phase".into(),
                key_headers: vec!["x-tenant-id".into()],
                async_precompression: false,
                ..Default::default()
            },
            Arc::clone(&storage),
        );

        let mut target = 0u32;
        let mut req_a = make_req(10, Method::GET, vec![("x-tenant-id", "acme")]);
        assert!(
            lookup
                .on_upstream_request(&mut req_a, &mut target)
                .is_continue()
        );

        let body = format!("{{\"items\":[1,2,3],\"pad\":\"{}\"}}", "a".repeat(260));
        let mut resp = L7Response::from_bytes(StatusCode::OK, body.into_bytes());
        resp.headers.insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        store.on_response(&req_a.state, &req_a.uri, &req_a.headers, &mut resp);
        assert_eq!(resp.headers.get(&X_CACHE).unwrap(), "MISS");

        let mut req_enc = make_req(
            10,
            Method::GET,
            vec![
                ("x-tenant-id", "acme"),
                ("accept-encoding", "zstd, br, gzip"),
            ],
        );
        match lookup.on_upstream_request(&mut req_enc, &mut target) {
            Action::Respond(hit) => {
                assert_eq!(hit.headers.get(&X_CACHE).unwrap(), "HIT");
                assert_eq!(
                    hit.headers.get(http::header::CONTENT_ENCODING).unwrap(),
                    "gzip"
                );
                assert_eq!(
                    hit.headers.get(http::header::VARY).unwrap(),
                    "Accept-Encoding"
                );
            }
            other => panic!("expected HIT, got {other:?}"),
        }

        let mut other_tenant = make_req(10, Method::GET, vec![("x-tenant-id", "globex")]);
        assert!(
            lookup
                .on_upstream_request(&mut other_tenant, &mut target)
                .is_continue()
        );

        let req_zstd_only = make_req(5, Method::GET, vec![("x-tenant-id", "acme")]);
        let key_hdrs = compile_key_headers(&["x-tenant-id".into()]).unwrap();
        let hash = storage.route_key_hash(
            &req_zstd_only.state,
            &req_zstd_only.uri,
            &req_zstd_only.headers,
            &key_hdrs,
        );
        storage.store_bytes(StoreBytesParams {
            hash,
            status: StatusCode::OK,
            content_type: Some(HeaderValue::from_static("text/plain")),
            ttl: Duration::from_secs(60),
            encoding: Some("zstd"),
            payload: b"zstd-bytes",
            is_public: true,
        });
        let _ = storage.merge_variants(
            hash,
            CompressedVariants {
                zstd: Some(Bytes::from_static(b"zstd-bytes")),
                gzip: None,
                brotli: None,
            },
        );

        let mut req_no_ae = make_req(5, Method::GET, vec![("x-tenant-id", "acme")]);
        assert!(
            lookup
                .on_upstream_request(&mut req_no_ae, &mut target)
                .is_continue()
        );
    }
}
