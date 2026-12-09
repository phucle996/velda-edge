use serde::{Deserialize, Serialize};
use velda_core::HttpMethod;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestMirrorConfig {
    pub mirror_upstream: String,
    pub sample_percent: f64,
    pub ignore_methods: Vec<String>,
}

impl Default for RequestMirrorConfig {
    fn default() -> Self {
        Self {
            mirror_upstream: String::new(),
            sample_percent: 100.0,
            ignore_methods: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct MethodMask(u32);

impl MethodMask {
    pub(super) fn from_methods(methods: &[String]) -> Self {
        let mut bits = 0u32;
        for m in methods {
            let parsed = HttpMethod::from_str_ascii_case(m.trim());
            if parsed != HttpMethod::Unknown {
                bits |= 1u32 << (parsed as u8);
            }
        }
        Self(bits)
    }

    #[inline(always)]
    pub(super) fn matches(self, method: HttpMethod) -> bool {
        (self.0 & (1u32 << (method as u8))) != 0
    }
}

#[inline]
pub(super) fn compute_threshold_u64(sample_percent: f64) -> u64 {
    if sample_percent <= 0.0 || sample_percent.is_nan() {
        0
    } else if sample_percent >= 100.0 {
        u64::MAX
    } else {
        let scaled = (sample_percent / 100.0) * (u64::MAX as f64);
        if scaled >= (u64::MAX as f64) {
            u64::MAX - 1
        } else {
            scaled.round() as u64
        }
    }
}
