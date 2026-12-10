use velda_etp::vercel_functions::VercelFunctionsEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked,
};

pub struct VercelFunctionsProvider {
    inner: StandardHttpBaked,
}

impl VercelFunctionsProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &VercelFunctionsEtpConfig) -> Self {
        let target = HttpTargetSpec {
            host_header: &etp_cfg.host_header,
            base_path: &etp_cfg.base_path,
            default_function: etp_cfg.default_function.as_deref(),
            custom_headers: &etp_cfg.custom_headers,
            bearer_token: etp_cfg.bearer_token.as_deref(),
            username: None,
            password: None,
            api_key: etp_cfg.api_key.as_deref(),
            api_key_header: etp_cfg.api_key_header.as_str(),
            hmac_secret: None,
            hmac_header: "",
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
