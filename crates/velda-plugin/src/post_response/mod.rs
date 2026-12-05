use std::sync::Arc;
use velda_core::L7Response;

use crate::capability::{Direction, PluginCapability, SupportedProtocols};

pub mod cors;
pub mod http_cache_store;
pub mod openai_token_quota;
pub mod response_compression;
pub mod response_header_mutation;
pub mod security_headers;

pub use cors::{CorsConfig, CorsOriginPattern, CorsResponsePlugin};
pub use http_cache_store::{HttpCacheStoreConfig, HttpCacheStorePlugin};
pub use openai_token_quota::{
    OpenAiTokenQuotaConfig, OpenAiTokenQuotaPlugin, SharedUsageArena, TokenUsage,
};
pub use response_compression::{
    CompressionAlgorithm, ResponseCompressionConfig, ResponseCompressionPlugin,
};
pub use response_header_mutation::{
    ResponseDynamicVar, ResponseHeaderMutationConfig, ResponseHeaderMutationPlugin,
    ResponseHeaderValueSpec,
};
pub use security_headers::SecurityHeadersPlugin;

pub trait PostResponsePlugin: Send + Sync {
    fn id(&self) -> &str;

    fn on_response(
        &self,
        req_state: &velda_core::RequestState,
        req_headers: &velda_core::HeaderWorkspace,
        resp: &mut L7Response,
    );

    fn capability(&self) -> PluginCapability;

    fn supported_protocols(&self) -> SupportedProtocols;

    #[inline(always)]
    fn direction(&self) -> Direction {
        Direction::Response
    }

    fn task_weight(&self) -> u8;

    #[inline(always)]
    fn etp_id(&self) -> Option<&str> {
        None
    }

    fn attach_etp(
        &self,
        _instance: &velda_etp::EtpInstance,
    ) -> Result<(), crate::error::PluginError> {
        Ok(())
    }

    #[inline]
    fn spawn_task(
        self: Arc<Self>,
        _handle: &crate::task::TaskHandle,
        _shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        None
    }
}

#[inline]
pub fn run_post_response_plugins(
    chain: &[Arc<dyn PostResponsePlugin>],
    req_state: &velda_core::RequestState,
    req_headers: &velda_core::HeaderWorkspace,
    resp: &mut L7Response,
) {
    for plugin in chain {
        plugin.on_response(req_state, req_headers, resp);
    }
}

#[inline]
pub fn owns_kind(kind: &str) -> bool {
    matches!(
        kind,
        "security_headers"
            | "cors"
            | "http_cache_store"
            | "response_header_mutation"
            | "response_compression"
            | "openai_token_quota"
    )
}

pub fn instantiate(
    config: &crate::config::PluginConfig,
) -> Result<Arc<dyn PostResponsePlugin>, crate::error::PluginError> {
    match config.kind.as_str() {
        "security_headers" => Ok(Arc::new(SecurityHeadersPlugin::from_config(config)?)),
        "cors" => Ok(Arc::new(CorsResponsePlugin::from_config(config)?)),
        "http_cache_store" => Ok(Arc::new(HttpCacheStorePlugin::from_config(config)?)),
        "response_header_mutation" => {
            Ok(Arc::new(ResponseHeaderMutationPlugin::from_config(config)?))
        }
        "response_compression" => Ok(Arc::new(ResponseCompressionPlugin::from_config(config)?)),
        "openai_token_quota" => Ok(Arc::new(OpenAiTokenQuotaPlugin::from_config(config)?)),
        other => Err(crate::error::PluginError::Config(format!(
            "Unsupported post_response plugin kind '{other}' for plugin '{}'",
            config.id
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::StatusCode;

    #[test]
    fn test_post_response_security_headers_injection() {
        let plugin = Arc::new(SecurityHeadersPlugin::new("sec-1"));
        let chain: Vec<Arc<dyn PostResponsePlugin>> = vec![plugin];

        let mut resp = L7Response::from_bytes(StatusCode::OK, "{\"status\":\"ok\"}");
        let req_state = velda_core::RequestState::default();
        let req_headers = velda_core::HeaderWorkspace::default();

        run_post_response_plugins(&chain, &req_state, &req_headers, &mut resp);

        assert!(resp.headers.contains_key("strict-transport-security"));
        assert_eq!(
            resp.headers.get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert_eq!(resp.headers.get("x-frame-options").unwrap(), "DENY");
        assert_eq!(
            resp.headers.get("referrer-policy").unwrap(),
            "strict-origin-when-cross-origin"
        );
    }

    #[test]
    fn test_post_response_cors_injection() {
        let plugin =
            Arc::new(CorsResponsePlugin::new("cors-1", "https://app.example.com", true).unwrap());
        let chain: Vec<Arc<dyn PostResponsePlugin>> = vec![plugin];

        let mut resp = L7Response::empty(StatusCode::NO_CONTENT);
        let req_state = velda_core::RequestState::default();
        let mut req_headers = velda_core::HeaderWorkspace::default();
        req_headers.insert(
            "origin",
            http::HeaderValue::from_static("https://app.example.com"),
        );

        run_post_response_plugins(&chain, &req_state, &req_headers, &mut resp);

        assert_eq!(
            resp.headers.get("access-control-allow-origin").unwrap(),
            "https://app.example.com"
        );
        assert_eq!(
            resp.headers
                .get("access-control-allow-credentials")
                .unwrap(),
            "true"
        );
        assert_eq!(resp.headers.get("vary").unwrap(), "Origin");
    }
}
