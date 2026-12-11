use velda_etp::http_faas::HttpFaasEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked,
};

pub struct HttpFaasProvider {
    inner: StandardHttpBaked,
}

impl HttpFaasProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &HttpFaasEtpConfig) -> Self {
        let target = HttpTargetSpec {
            host_header: &etp_cfg.host_header,
            base_path: &etp_cfg.base_path,
            default_function: etp_cfg.default_function.as_deref(),
            custom_headers: &etp_cfg.custom_headers,
            bearer_token: etp_cfg.bearer_token.as_deref(),
            username: etp_cfg.username.as_deref(),
            password: etp_cfg.password.as_deref(),
            api_key: etp_cfg.api_key.as_deref(),
            api_key_header: etp_cfg.api_key_header.as_str(),
            hmac_secret: etp_cfg.hmac_secret.as_deref(),
            hmac_header: etp_cfg.hmac_header.as_str(),
        };
        Self {
            inner: StandardHttpBaked::bake(plugin_cfg, &target, &[]),
        }
    }

    #[inline]
    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        self.inner.build_request(input)
    }
}
