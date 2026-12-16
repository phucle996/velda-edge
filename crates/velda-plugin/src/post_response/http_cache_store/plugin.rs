use std::sync::Arc;
use std::time::Duration;

use http::header::HeaderValue;
use http::{Method, StatusCode};
use velda_core::L7Response;
use velda_core::lut::HttpMethod;
use velda_core::memory::header::HeaderKey;

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::http_cache::{
    CC_FLAG_PRIVATE, CompiledKeyHeader, CompressedVariants, HttpCacheRegistry, HttpCacheStorage,
    SLAB_SIZE, StoreBytesParams, compile_key_headers, parse_cache_control_fast,
};
use crate::post_response::PostResponsePlugin;

const KEY_X_CACHE: HeaderKey = HeaderKey::from_static("x-cache");
const KEY_CACHE_CONTROL: HeaderKey = HeaderKey::from_static("cache-control");
const KEY_AUTHORIZATION: HeaderKey = HeaderKey::from_static("authorization");
const KEY_CONTENT_TYPE: HeaderKey = HeaderKey::from_static("content-type");
const KEY_CONTENT_ENCODING: HeaderKey = HeaderKey::from_static("content-encoding");
const KEY_AGE: HeaderKey = HeaderKey::from_static("age");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCacheStoreConfig {
    pub zone: String,
    pub cacheable_methods: Vec<Method>,
    pub cacheable_status: Vec<StatusCode>,
    pub max_payload_bytes: usize,
    pub default_ttl_secs: u64,
    pub respect_cache_control: bool,
    pub bypass_authenticated_requests: bool,
    pub key_headers: Vec<String>,
    pub async_precompression: bool,
    pub max_memory_mb: usize,
}

impl Default for HttpCacheStoreConfig {
    fn default() -> Self {
        Self {
            zone: "default".to_string(),
            cacheable_methods: vec![Method::GET, Method::HEAD],
            cacheable_status: vec![
                StatusCode::OK,
                StatusCode::NON_AUTHORITATIVE_INFORMATION,
                StatusCode::NO_CONTENT,
                StatusCode::PARTIAL_CONTENT,
                StatusCode::MULTIPLE_CHOICES,
                StatusCode::MOVED_PERMANENTLY,
                StatusCode::NOT_FOUND,
            ],
            max_payload_bytes: SLAB_SIZE,
            default_ttl_secs: 300,
            respect_cache_control: true,
            bypass_authenticated_requests: true,
            key_headers: Vec::new(),
            async_precompression: true,
            max_memory_mb: 256,
        }
    }
}

pub struct HttpCacheStorePlugin {
    pub id: String,
    pub config: HttpCacheStoreConfig,
    pub storage: Arc<HttpCacheStorage>,
    method_mask: u32,
    compiled_key_headers: Box<[CompiledKeyHeader]>,
    auth_in_key: bool,
}

impl std::fmt::Debug for HttpCacheStorePlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpCacheStorePlugin")
            .field("id", &self.id)
            .field("config", &self.config)
            .field("storage", &self.storage.name)
            .finish()
    }
}

impl HttpCacheStorePlugin {
    pub fn new(id: impl Into<String>, config: HttpCacheStoreConfig) -> Self {
        let max_bytes = config.max_memory_mb.max(1) * 1024 * 1024;
        let default_ttl = Duration::from_secs(config.default_ttl_secs.max(1));
        let storage =
            HttpCacheRegistry::global().get_or_create(&config.zone, max_bytes, default_ttl);
        Self::with_storage(id, config, storage)
    }

    pub fn with_storage(
        id: impl Into<String>,
        config: HttpCacheStoreConfig,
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

        Self {
            id: id.into(),
            config,
            storage,
            method_mask,
            compiled_key_headers,
            auth_in_key,
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_http_cache_store_config(&config.id, &config.config)
            .map_err(|e| {
            PluginError::Config(format!(
                "Invalid http_cache_store configuration for '{}': {e}",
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

        let mut cacheable_status = Vec::with_capacity(cfg.cacheable_status.len());
        for code in cfg.cacheable_status {
            let status = StatusCode::from_u16(code).map_err(|e| {
                PluginError::Config(format!(
                    "Invalid status code {code} in plugin '{}': {e}",
                    config.id
                ))
            })?;
            cacheable_status.push(status);
        }

        let _compiled = compile_key_headers(&cfg.key_headers).map_err(|e| {
            PluginError::Config(format!(
                "Invalid key_headers in plugin '{}': {e}",
                config.id
            ))
        })?;

        Ok(Self::new(
            &config.id,
            HttpCacheStoreConfig {
                zone: cfg.zone,
                cacheable_methods,
                cacheable_status,
                max_payload_bytes: cfg.max_payload_bytes,
                default_ttl_secs: cfg.default_ttl_secs,
                respect_cache_control: cfg.respect_cache_control,
                bypass_authenticated_requests: cfg.bypass_authenticated_requests,
                key_headers: cfg.key_headers,
                async_precompression: cfg.async_precompression,
                max_memory_mb: cfg.max_memory_mb,
            },
        ))
    }
}

#[inline]
fn is_compressible_mime(content_type: Option<&HeaderValue>) -> bool {
    let Some(ct_val) = content_type else {
        return false;
    };
    let Ok(ct_str) = ct_val.to_str() else {
        return false;
    };
    let ct = ct_str.split(';').next().unwrap_or("").trim();
    ct.starts_with("text/")
        || ct.starts_with("application/json")
        || ct.starts_with("application/javascript")
        || ct.starts_with("application/xml")
        || ct.starts_with("image/svg+xml")
        || ct.starts_with("application/wasm")
}

#[inline]
fn precompress_variants(body: &[u8]) -> CompressedVariants {
    use crate::post_response::response_compression::{encode_brotli, encode_gzip, encode_zstd};

    let gzip = encode_gzip(body, 1).ok().filter(|c| c.len() < body.len());
    let brotli = encode_brotli(body, 2).ok().filter(|c| c.len() < body.len());
    let zstd = encode_zstd(body, 1).ok().filter(|c| c.len() < body.len());

    CompressedVariants { gzip, brotli, zstd }
}

impl PostResponsePlugin for HttpCacheStorePlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    fn on_response(
        &self,
        req_state: &velda_core::RequestState,
        req_uri: &http::Uri,
        req_headers: &velda_core::HeaderWorkspace,
        resp: &mut L7Response,
    ) {
        if resp
            .headers
            .get_prehashed(&KEY_X_CACHE)
            .is_some_and(|v| v == "HIT")
        {
            return;
        }

        if (self.method_mask & (1u32 << (req_state.method as u8))) == 0 {
            return;
        }

        if !self.config.cacheable_status.contains(&resp.status) {
            resp.headers
                .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
            return;
        }

        let mut computed_ttl = Duration::from_secs(self.config.default_ttl_secs.max(1));
        let mut is_public = false;

        if self.config.respect_cache_control {
            if let Some(req_cc) = req_headers
                .get(http::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok())
                && req_cc.to_ascii_lowercase().contains("no-store")
            {
                resp.headers
                    .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
                return;
            }
            if let Some(cc) = resp.headers.get_prehashed(&KEY_CACHE_CONTROL) {
                let parsed = parse_cache_control_fast(cc.as_bytes());
                if parsed.is_no_cache_or_no_store() || (parsed.flags & CC_FLAG_PRIVATE) != 0 {
                    resp.headers
                        .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
                    return;
                }

                if parsed.is_public_or_s_maxage() {
                    is_public = true;
                }

                if let Some(ttl_secs) = parsed.effective_ttl_secs() {
                    if ttl_secs == 0 {
                        resp.headers
                            .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
                        return;
                    }
                    computed_ttl = Duration::from_secs(ttl_secs as u64);
                }
            }
        }

        if resp.headers.contains_key(http::header::SET_COOKIE)
            || resp
                .headers
                .get(http::header::VARY)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(',').any(|tok| {
                        let t = tok.trim();
                        t == "*" || (!t.is_empty() && !t.eq_ignore_ascii_case("accept-encoding"))
                    })
                })
        {
            resp.headers
                .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
            return;
        }

        let has_auth = req_headers.contains_prehashed(&KEY_AUTHORIZATION)
            || req_headers.contains_key(http::header::COOKIE);
        if has_auth && self.config.bypass_authenticated_requests && !self.auth_in_key && !is_public
        {
            resp.headers
                .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
            return;
        }

        if resp.body.is_empty() {
            return;
        }
        let body_len = resp.body.len();
        if body_len > self.config.max_payload_bytes || body_len > SLAB_SIZE {
            resp.headers
                .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("BYPASS"));
            return;
        }

        let hash = self.storage.route_key_hash(
            req_state,
            req_uri,
            req_headers,
            &self.compiled_key_headers,
        );

        let content_type = resp.headers.get_prehashed(&KEY_CONTENT_TYPE).cloned();
        let encoding = resp
            .headers
            .get_prehashed(&KEY_CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .map(str::trim);
        let should_precompress =
            encoding.is_none() && body_len >= 256 && is_compressible_mime(content_type.as_ref());

        let payload_slice = resp.body.as_slice();
        self.storage.store_bytes(StoreBytesParams {
            hash,
            status: resp.status,
            content_type,
            ttl: computed_ttl,
            encoding,
            payload: payload_slice,
            is_public,
        });

        if should_precompress {
            if self.config.async_precompression
                && let Ok(handle) = tokio::runtime::Handle::try_current()
            {
                let storage = Arc::clone(&self.storage);
                let body_owned = match &resp.body {
                    velda_core::Body::Bytes(b) => b.clone(),
                    _ => bytes::Bytes::copy_from_slice(payload_slice),
                };
                handle.spawn_blocking(move || {
                    let variants = precompress_variants(body_owned.as_ref());
                    storage.merge_variants(hash, variants);
                });
            } else {
                let variants = precompress_variants(payload_slice);
                self.storage.merge_variants(hash, variants);
            }
        }

        resp.headers
            .insert_prehashed(&KEY_X_CACHE, HeaderValue::from_static("MISS"));
        resp.headers
            .insert_prehashed(&KEY_AGE, HeaderValue::from_static("0"));
    }

    fn capability(&self) -> PluginCapability {
        PluginCapability::new(AccessLevel::Write, AccessLevel::Read)
    }

    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_cache::X_CACHE;
    use velda_core::{HeaderWorkspace, RequestState};

    #[test]
    fn cache_store_bypass() {
        velda_core::clock::init_clock();
        let storage = Arc::new(HttpCacheStorage::new(
            "test_store_rules",
            4 * 1024 * 1024,
            Duration::from_secs(60),
        ));
        let plugin = HttpCacheStorePlugin::with_storage(
            "http_cache_store",
            HttpCacheStoreConfig {
                zone: "test_store_rules".into(),
                async_precompression: false,
                ..Default::default()
            },
            Arc::clone(&storage),
        );

        let mut req_state = RequestState::new(1).with_method(HttpMethod::Get);
        req_state.set_route(42);
        let req_headers = HeaderWorkspace::new(4);

        let mut resp_no_cache =
            L7Response::from_bytes(StatusCode::OK, b"secret-dynamic".as_slice());
        resp_no_cache.headers.insert(
            http::header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        );
        let uri = http::Uri::from_static("/items/1");
        plugin.on_response(&req_state, &uri, &req_headers, &mut resp_no_cache);
        assert_eq!(resp_no_cache.headers.get(&X_CACHE).unwrap(), "BYPASS");

        let hash = storage.route_key_hash(&req_state, &uri, &req_headers, &[]);
        assert!(storage.get(hash).is_none());

        req_state.set_method(HttpMethod::Post);
        let mut resp_post = L7Response::from_bytes(StatusCode::OK, b"created".as_slice());
        plugin.on_response(&req_state, &uri, &req_headers, &mut resp_post);
        assert!(resp_post.headers.get(&X_CACHE).is_none());
        let post_hash = storage.route_key_hash(&req_state, &uri, &req_headers, &[]);
        assert!(storage.get(post_hash).is_none());
    }
}
