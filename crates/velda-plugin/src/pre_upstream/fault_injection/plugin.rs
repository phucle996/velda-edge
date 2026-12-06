use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, InternalStatus, L7Request};

use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::pre_upstream::PreUpstreamPlugin;

use super::condition::{
    FaultCondition, FaultHeaderMatchRule, IpRangeMatcher, KEY_FAULT_ABORT_STATUS,
    KEY_FAULT_DELAY_MS,
};

static GLOBAL_SEED: AtomicU64 = AtomicU64::new(0x853c_49e6_748f_ea9b);

thread_local! {
    static RNG_STATE: Cell<u64> = const { Cell::new(0) };
}

#[inline(always)]
fn fast_random_u64() -> u64 {
    RNG_STATE.with(|cell| {
        let mut x = cell.get();
        if x == 0 {
            let seed = GLOBAL_SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
            let mut z = seed ^ 0xbf58_476d_1ce4_e5b9;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x = z ^ (z >> 31);
            if x == 0 {
                x = 0x853c_49e6_748f_ea9b;
            }
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        cell.set(x);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    })
}

#[inline(always)]
fn percentage_to_threshold_32(percentage: f64) -> u32 {
    if percentage <= 0.0 {
        0
    } else if percentage >= 100.0 {
        u32::MAX
    } else {
        ((percentage / 100.0) * (u32::MAX as f64)) as u32
    }
}

#[inline(always)]
fn fast_reduce(val: u64, n: usize) -> usize {
    ((val as u128 * n as u128) >> 64) as usize
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultDelayConfig {
    threshold: u32,
    min_ms: u64,
    max_ms: u64,
    fixed_dur: Duration,
}

impl FaultDelayConfig {
    pub fn new(percentage: f64, min_ms: u64, max_ms: u64) -> Result<Self, String> {
        if !(0.0..=100.0).contains(&percentage) {
            return Err(format!(
                "Delay percentage must be between 0.0 and 100.0, got {percentage}"
            ));
        }
        if min_ms > max_ms {
            return Err(format!(
                "min_delay_ms ({min_ms}) cannot be greater than max_delay_ms ({max_ms})"
            ));
        }

        let fixed_dur = if min_ms == max_ms {
            Duration::from_millis(min_ms)
        } else {
            Duration::ZERO
        };

        Ok(Self {
            threshold: percentage_to_threshold_32(percentage),
            min_ms,
            max_ms,
            fixed_dur,
        })
    }

    #[inline]
    fn evaluate_with_roll(&self, override_ms: Option<u64>, roll32: u32) -> Option<Duration> {
        if let Some(ms) = override_ms {
            return Some(Duration::from_millis(ms));
        }
        if self.threshold == 0 || (self.threshold < u32::MAX && roll32 >= self.threshold) {
            return None;
        }
        if self.min_ms == self.max_ms {
            return Some(self.fixed_dur);
        }
        let delta = (self.max_ms - self.min_ms) as usize;
        let ms = self.min_ms + (fast_reduce(fast_random_u64(), delta + 1) as u64);
        Some(Duration::from_millis(ms))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultAbortConfig {
    threshold: u32,
    status: InternalStatus,
}

impl FaultAbortConfig {
    pub fn new(percentage: f64, status: InternalStatus) -> Result<Self, String> {
        if !(0.0..=100.0).contains(&percentage) {
            return Err(format!(
                "Abort percentage must be between 0.0 and 100.0, got {percentage}"
            ));
        }
        if !status.is_aborted() {
            return Err(format!(
                "Abort InternalStatus must be an aborted state, got '{}'",
                status.as_str()
            ));
        }
        Ok(Self {
            threshold: percentage_to_threshold_32(percentage),
            status,
        })
    }

    #[inline]
    fn evaluate_with_roll(
        &self,
        override_status: Option<InternalStatus>,
        roll32: u32,
    ) -> Option<InternalStatus> {
        if let Some(status) = override_status.filter(|s| s.is_aborted()) {
            return Some(status);
        }
        if self.threshold == 0 || (self.threshold < u32::MAX && roll32 >= self.threshold) {
            return None;
        }
        Some(self.status)
    }
}

#[repr(C, align(64))]
#[derive(Debug, Clone)]
pub struct FaultInjectionPlugin {
    active_mask: u64,
    condition: FaultCondition,
    delay: Option<FaultDelayConfig>,
    abort: Option<FaultAbortConfig>,
    id: String,
}

impl FaultInjectionPlugin {
    pub fn new(
        id: impl Into<String>,
        condition: FaultCondition,
        delay: Option<FaultDelayConfig>,
        abort: Option<FaultAbortConfig>,
    ) -> Self {
        let d_thresh = delay.as_ref().map_or(0, |d| d.threshold) as u64;
        let a_thresh = abort.as_ref().map_or(0, |a| a.threshold) as u64;
        let override_bit = u64::from(condition.allow_header_override);
        let active_mask = d_thresh | (a_thresh << 32) | override_bit;

        Self {
            active_mask,
            condition,
            delay,
            abort,
            id: id.into(),
        }
    }

    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_fault_injection_config(&config.id, &config.config)?;

        let ip_matcher = if !cfg.scope.client_ips.is_empty() {
            Some(
                IpRangeMatcher::from_cidrs(&cfg.scope.client_ips).map_err(|e| {
                    PluginError::Config(format!(
                        "Plugin '{}': IP range matcher error: {e}",
                        config.id
                    ))
                })?,
            )
        } else {
            None
        };

        let header_match = if let Some(hm) = &cfg.scope.header_match {
            let name = HeaderName::from_bytes(hm.name.as_bytes()).map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{}': invalid header name '{}' in scope.header_match: {e}",
                    config.id, hm.name
                ))
            })?;
            Some(match &hm.exact_match {
                Some(val) => FaultHeaderMatchRule::exact(name, val.clone()),
                None => FaultHeaderMatchRule::present(name),
            })
        } else {
            None
        };

        let condition = FaultCondition {
            ip_matcher,
            header_match,
            allow_header_override: cfg.scope.allow_header_override,
            max_override_delay_ms: cfg.scope.max_override_delay_ms,
        };

        let delay_cfg = if cfg.delay.enabled && cfg.delay.percentage > 0 {
            Some(
                FaultDelayConfig::new(
                    cfg.delay.percentage as f64,
                    cfg.delay.fixed_delay_ms,
                    cfg.delay.fixed_delay_ms,
                )
                .map_err(|e| {
                    PluginError::Config(format!("Plugin '{}': delay error: {e}", config.id))
                })?,
            )
        } else if cfg.scope.allow_header_override {
            Some(
                FaultDelayConfig::new(0.0, 0, cfg.scope.max_override_delay_ms).map_err(|e| {
                    PluginError::Config(format!(
                        "Plugin '{}': delay override init error: {e}",
                        config.id
                    ))
                })?,
            )
        } else {
            None
        };

        let abort_cfg = if cfg.abort.enabled && cfg.abort.percentage > 0 {
            let status =
                InternalStatus::from_name(&cfg.abort.internal_status).ok_or_else(|| {
                    PluginError::Config(format!(
                        "Plugin '{}': invalid abort.internal_status '{}'",
                        config.id, cfg.abort.internal_status
                    ))
                })?;
            Some(
                FaultAbortConfig::new(cfg.abort.percentage as f64, status).map_err(|e| {
                    PluginError::Config(format!("Plugin '{}': abort error: {e}", config.id))
                })?,
            )
        } else if cfg.scope.allow_header_override {
            let default_status = InternalStatus::from_name(&cfg.abort.internal_status)
                .filter(|s| s.is_aborted())
                .unwrap_or(InternalStatus::ServiceUnavailable);
            Some(FaultAbortConfig::new(0.0, default_status).map_err(|e| {
                PluginError::Config(format!(
                    "Plugin '{}': abort override init error: {e}",
                    config.id
                ))
            })?)
        } else {
            None
        };

        Ok(Self::new(&config.id, condition, delay_cfg, abort_cfg))
    }
}

impl PreUpstreamPlugin for FaultInjectionPlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        0
    }

    #[inline]
    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        let (override_delay, override_abort) = if self.condition.allow_header_override {
            self.condition.extract_overrides(req)
        } else {
            (None, None)
        };
        if req.headers.contains_prehashed(&KEY_FAULT_DELAY_MS) {
            req.headers.remove("x-fault-delay-ms");
        }
        if req.headers.contains_prehashed(&KEY_FAULT_ABORT_STATUS) {
            req.headers.remove("x-fault-abort-status");
        }

        if self.active_mask == 0 {
            return Action::Continue;
        }

        if !self.condition.matches(req) {
            return Action::Continue;
        }

        let need_delay_roll = override_delay.is_none()
            && self
                .delay
                .as_ref()
                .is_some_and(|d| d.threshold > 0 && d.threshold < u32::MAX);
        let need_abort_roll = override_abort.is_none()
            && self
                .abort
                .as_ref()
                .is_some_and(|a| a.threshold > 0 && a.threshold < u32::MAX);

        let r = if need_delay_roll || need_abort_roll {
            fast_random_u64()
        } else {
            0
        };

        let delay_dur = self
            .delay
            .as_ref()
            .and_then(|d| d.evaluate_with_roll(override_delay, (r >> 32) as u32));
        let abort_status = self
            .abort
            .as_ref()
            .and_then(|a| a.evaluate_with_roll(override_abort, r as u32));

        match (delay_dur, abort_status) {
            (Some(dur), Some(status)) => {
                req.headers.insert_bypass(
                    HeaderName::from_static("x-velda-fault"),
                    HeaderValue::from_static("abort"),
                );
                Action::delay(dur, Action::Status(status))
            }
            (Some(dur), None) => Action::delay(dur, Action::Continue),
            (None, Some(status)) => {
                req.headers.insert_bypass(
                    HeaderName::from_static("x-velda-fault"),
                    HeaderValue::from_static("abort"),
                );
                Action::Status(status)
            }
            (None, None) => Action::Continue,
        }
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::header_only(AccessLevel::Write)
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP.union(SupportedProtocols::GRPC)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Method, Uri, Version};
    use velda_core::{Body, HeaderWorkspace};

    #[test]
    fn inject_fault() {
        let scoped = FaultInjectionPlugin::from_config(&PluginConfig {
            id: "fault_injection".into(),
            kind: "fault_injection".into(),
            config: serde_json::json!({
                "scope": {
                    "client_ips": ["10.0.0.0/8"],
                    "header_match": { "name": "x-chaos-test", "exact_match": "enabled" },
                    "allow_header_override": true,
                    "max_override_delay_ms": 500
                },
                "delay": { "enabled": true, "fixed_delay_ms": 150, "percentage": 100 },
                "abort": { "enabled": true, "internal_status": "upstream_timeout", "percentage": 100 }
            }),
        })
        .unwrap();

        let mut target = 1;
        let mut h_outside = HeaderWorkspace::empty(2);
        h_outside.insert(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("203.0.113.1"),
        );
        let mut req_outside = L7Request::new(
            Method::GET,
            Uri::from_static("/api"),
            Version::HTTP_11,
            h_outside,
            Body::Empty,
        );
        assert!(matches!(
            scoped.on_upstream_request(&mut req_outside, &mut target),
            Action::Continue
        ));

        let mut h_match = HeaderWorkspace::empty(6);
        h_match.insert(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("10.1.2.3"),
        );
        h_match.insert(
            HeaderName::from_static("x-chaos-test"),
            HeaderValue::from_static("enabled"),
        );
        h_match.insert(
            HeaderName::from_static("x-fault-delay-ms"),
            HeaderValue::from_static("9999"),
        );
        h_match.insert(
            HeaderName::from_static("x-fault-abort-status"),
            HeaderValue::from_static("rate_limited"),
        );
        let mut req_match = L7Request::new(
            Method::POST,
            Uri::from_static("/pkg.Svc/Call"),
            Version::HTTP_2,
            h_match,
            Body::Empty,
        );
        match scoped.on_upstream_request(&mut req_match, &mut target) {
            Action::Delay { duration, and_then } => {
                assert_eq!(duration, Duration::from_millis(500));
                assert!(matches!(
                    *and_then,
                    Action::Status(InternalStatus::RateLimited)
                ));
            }
            other => panic!("expected Delay(RateLimited), got {other:?}"),
        }
        assert!(!req_match.headers.contains_key("x-fault-delay-ms"));
        assert!(!req_match.headers.contains_key("x-fault-abort-status"));
        req_match.headers.retain_bypass_only();
        assert_eq!(req_match.headers.get("x-velda-fault").unwrap(), "abort");
    }
}
