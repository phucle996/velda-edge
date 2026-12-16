use crate::config::PluginConfig;
use http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use http::{HeaderValue, StatusCode};
use velda_core::{Body, L7Response};

use super::config::ResponseCompressionConfig;
use super::dictionary::ZstdDictionaryConfig;
use super::engine::compress_payload_with_dict;
use super::negotiation::{CompressionAlgorithm, negotiate_algorithm};
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;

#[derive(Debug, Clone)]
pub struct ResponseCompressionPlugin {
    id: String,
    config: ResponseCompressionConfig,
}

impl ResponseCompressionPlugin {
    pub fn new(id: impl Into<String>, config: ResponseCompressionConfig) -> Self {
        Self {
            id: id.into(),
            config,
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg =
            super::validation::validate_response_compression_config(&config.id, &config.config)
                .map_err(|e| {
                    PluginError::Config(format!(
                        "Invalid response_compression configuration for '{}': {e}",
                        config.id
                    ))
                })?;

        let mut algorithms = Vec::with_capacity(cfg.algorithms.len());
        for item in &cfg.algorithms {
            let algo = CompressionAlgorithm::from_token(item).ok_or_else(|| {
                PluginError::Config(format!(
                    "Unsupported compression algorithm '{item}' in plugin '{}'",
                    config.id
                ))
            })?;
            algorithms.push(algo);
        }

        let zstd_dict = ZstdDictionaryConfig::from_optional_str(cfg.zstd_dict.as_deref());

        let content_types = cfg
            .content_types
            .into_iter()
            .map(|s| s.to_lowercase())
            .collect();

        Ok(Self::new(
            &config.id,
            ResponseCompressionConfig {
                algorithms,
                min_length: cfg.min_length_bytes,
                gzip_level: cfg.gzip_level,
                brotli_level: cfg.brotli_level,
                zstd_level: cfg.zstd_level,
                zstd_dict,
                content_types,
            },
        ))
    }

    #[inline]
    fn is_compressible_content_type(&self, resp: &L7Response) -> bool {
        let content_type = match resp.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
            Some(ct) => ct,
            None => return false,
        };

        let media_type = content_type.split(';').next().unwrap_or("").trim();

        self.config.content_types.iter().any(|pattern| {
            media_type
                .get(..pattern.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(pattern))
        })
    }
}

impl PostResponsePlugin for ResponseCompressionPlugin {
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
        _req_state: &velda_core::RequestState,
        _req_uri: &http::Uri,
        req_headers: &velda_core::HeaderWorkspace,
        resp: &mut L7Response,
    ) {
        if self.config.algorithms.is_empty() || self.config.content_types.is_empty() {
            return;
        }

        if resp.status == StatusCode::NO_CONTENT
            || resp.status == StatusCode::NOT_MODIFIED
            || resp.status.is_informational()
        {
            return;
        }

        if resp.headers.contains_key(CONTENT_ENCODING) {
            return;
        }
        if resp
            .headers
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|cc| cc.to_ascii_lowercase().contains("no-transform"))
        {
            return;
        }

        let original_bytes = resp.body.as_slice();

        if original_bytes.is_empty()
            || original_bytes.len() < self.config.min_length
            || original_bytes.len() > 16 * 1024 * 1024
        {
            return;
        }

        if !self.is_compressible_content_type(resp) {
            return;
        }

        let accept_encoding = req_headers.get(ACCEPT_ENCODING);
        let selected_algo = match negotiate_algorithm(accept_encoding, &self.config.algorithms) {
            Some(algo) => algo,
            None => return,
        };

        let compressed = match compress_payload_with_dict(
            original_bytes,
            selected_algo,
            self.config.gzip_level,
            self.config.brotli_level,
            self.config.zstd_level,
            self.config.zstd_dict.as_bytes(),
        ) {
            Ok(bytes) => bytes,
            Err(e) => {
                log_compression_failure(&self.id, selected_algo, &e);
                return;
            }
        };

        if compressed.len() >= original_bytes.len() {
            return;
        }

        let new_len = compressed.len();
        resp.body = Body::Bytes(compressed);

        resp.headers.set_u64(CONTENT_LENGTH, new_len as u64);

        resp.headers
            .insert(CONTENT_ENCODING, selected_algo.as_header_value());
        if let Some(etag) = resp.headers.get(http::header::ETAG).cloned()
            && let Some(raw) = etag.as_bytes().strip_prefix(b"\"")
        {
            let mut weak = Vec::with_capacity(raw.len() + 3);
            weak.extend_from_slice(b"W/\"");
            weak.extend_from_slice(raw);
            if let Ok(weak_val) = HeaderValue::from_bytes(&weak) {
                resp.headers.insert(http::header::ETAG, weak_val);
            }
        }

        if let Some(existing_vary) = resp.headers.get(VARY).and_then(|v| v.to_str().ok()) {
            let has_vary = existing_vary.split(',').any(|part| {
                part.trim().eq_ignore_ascii_case("accept-encoding") || part.trim() == "*"
            });

            if !has_vary {
                append_vary_accept_encoding(resp);
            }
        } else {
            const VARY_ACCEPT_ENCODING: HeaderValue = HeaderValue::from_static("Accept-Encoding");
            resp.headers.insert(VARY, VARY_ACCEPT_ENCODING);
        }
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability {
            header: AccessLevel::Write,
            payload: AccessLevel::Write,
        }
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }
}

#[cold]
#[inline(never)]
fn log_compression_failure(
    plugin_id: &str,
    selected_algo: CompressionAlgorithm,
    err: &dyn std::fmt::Display,
) {
    tracing::debug!(
        plugin = %plugin_id,
        error = %err,
        algorithm = %selected_algo.as_str(),
        "Failed to compress response payload; falling back to uncompressed body"
    );
}

#[cold]
#[inline(never)]
fn append_vary_accept_encoding(resp: &mut L7Response) {
    let Some(existing_vary) = resp.headers.get(VARY).and_then(|v| v.to_str().ok()) else {
        return;
    };
    const SUFFIX: &[u8] = b", Accept-Encoding";
    let eb = existing_vary.as_bytes();
    let mut stack_buf = [0u8; 512];
    let total = eb.len().saturating_add(SUFFIX.len());
    let hv = if let Some(dst) = stack_buf.get_mut(..total) {
        let (dst_head, dst_tail) = dst.split_at_mut(eb.len());
        dst_head.copy_from_slice(eb);
        dst_tail.copy_from_slice(SUFFIX);
        HeaderValue::from_bytes(dst).ok()
    } else {
        let mut heap = String::with_capacity(eb.len() + SUFFIX.len());
        heap.push_str(existing_vary);
        heap.push_str(", Accept-Encoding");
        HeaderValue::from_str(&heap).ok()
    };
    if let Some(hv) = hv {
        resp.headers.insert(VARY, hv);
    }
}
