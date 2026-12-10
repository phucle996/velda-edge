use velda_etp::cloudflare_workers::CloudflareWorkersEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{
    FaasInvocationInput, HttpTargetSpec, StandardHttpBaked,
};

pub struct CloudflareWorkersProvider {
    inner: StandardHttpBaked,
}

impl CloudflareWorkersProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &CloudflareWorkersEtpConfig) -> Self {
        let mut cf_headers = Vec::with_capacity(2);
        if let Some(cid) = etp_cfg.client_id.as_deref() {
            cf_headers.push(("CF-Access-Client-Id", cid));
        }
        if let Some(csec) = etp_cfg.client_secret.as_deref() {
            cf_headers.push(("CF-Access-Client-Secret", csec));
        }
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
            hmac_secret: etp_cfg.hmac_secret.as_deref(),
            hmac_header: etp_cfg.hmac_header.as_deref().unwrap_or("X-Signature-256"),
        };
        Self {
            inner: StandardHttpBaked::bake(plugin_cfg, &target, &cf_headers),
        }
    }

    #[inline]
    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        self.inner.build_request(input)
    }
}
