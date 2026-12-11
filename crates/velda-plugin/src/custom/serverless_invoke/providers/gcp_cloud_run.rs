use velda_etp::gcp_cloud_run::GcpCloudRunEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked,
};

pub struct GcpCloudRunProvider {
    inner: StandardHttpBaked,
}

impl GcpCloudRunProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &GcpCloudRunEtpConfig) -> Self {
        let target = HttpTargetSpec {
            host_header: &etp_cfg.host_header,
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
