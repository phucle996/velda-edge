use velda_etp::knative::KnativeEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked,
};

pub struct KnativeProvider {
    inner: StandardHttpBaked,
}

impl KnativeProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &KnativeEtpConfig) -> Self {
        let target = HttpTargetSpec {
            host_header: &etp_cfg.service_host,
            base_path: &etp_cfg.base_path,
            default_function: etp_cfg.default_function.as_deref(),
            custom_headers: &etp_cfg.custom_headers,
            bearer_token: etp_cfg.bearer_token.as_deref(),
            username: None,
            password: None,
            api_key: None,
            api_key_header: "",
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
