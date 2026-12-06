use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[inline(always)]
pub(super) const fn is_bodyless_status(status_code: u16) -> bool {
    matches!(status_code, 204 | 205 | 304)
}

#[inline(always)]
pub(super) const fn forbids_content_length(status_code: u16) -> bool {
    matches!(status_code, 204 | 304)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestTerminationConfig {
    pub status_code: u16,
    pub body: String,
    pub content_type: String,
    pub headers: HashMap<String, String>,
}
