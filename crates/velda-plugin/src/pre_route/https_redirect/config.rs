use serde::{Deserialize, Serialize};

#[inline(always)]
const fn default_status_code() -> u16 {
    308
}

#[inline(always)]
const fn default_https_port() -> u16 {
    443
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HttpsRedirectConfig {
    #[serde(default = "default_status_code")]
    pub status_code: u16,

    #[serde(default = "default_https_port")]
    pub https_port: u16,
}

impl Default for HttpsRedirectConfig {
    fn default() -> Self {
        Self {
            status_code: default_status_code(),
            https_port: default_https_port(),
        }
    }
}
