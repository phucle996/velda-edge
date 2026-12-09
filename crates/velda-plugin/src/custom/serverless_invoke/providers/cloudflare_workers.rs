use velda_etp::FaasEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{FaasInvocationInput, StandardHttpBaked};

pub struct CloudflareWorkersProvider {
    inner: StandardHttpBaked,
}

impl CloudflareWorkersProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &FaasEtpConfig) -> Self {
        let mut cf_headers = Vec::with_capacity(2);
        if let Some(cid) = etp_cfg.client_id.as_deref() {
            cf_headers.push(("CF-Access-Client-Id", cid));
        }
        if let Some(csec) = etp_cfg.client_secret.as_deref() {
            cf_headers.push(("CF-Access-Client-Secret", csec));
        }
        Self {
            inner: StandardHttpBaked::bake(plugin_cfg, etp_cfg, &etp_cfg.host_header, &cf_headers),
        }
    }

    #[inline]
    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        self.inner.build_request(input)
    }
}
