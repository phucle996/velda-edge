use velda_etp::FaasEtpConfig;

use crate::custom::serverless_invoke::config::ServerlessInvokeConfig;
use crate::custom::serverless_invoke::providers::{FaasInvocationInput, StandardHttpBaked};

pub struct KnativeProvider {
    inner: StandardHttpBaked,
}

impl KnativeProvider {
    pub fn bake(plugin_cfg: &ServerlessInvokeConfig, etp_cfg: &FaasEtpConfig) -> Self {
        let host_header = etp_cfg
            .service_host
            .as_deref()
            .unwrap_or(&etp_cfg.host_header);
        Self {
            inner: StandardHttpBaked::bake(plugin_cfg, etp_cfg, host_header, &[]),
        }
    }

    #[inline]
    pub fn build_request(&self, input: &FaasInvocationInput) -> Vec<u8> {
        self.inner.build_request(input)
    }
}
