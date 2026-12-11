use serde::{Deserialize, Serialize};

pub const MAX_BODY_SCAN_BYTES: usize = 32_768;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WafLiteConfig {
    #[serde(default)]
    pub patterns: Vec<String>,
}
