use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum InternalStatus {
    Completed = 0,
    ClientCanceled = 1,
    UpstreamError = 2,
    UpstreamTimeout = 3,
    RequestTimeout = 4,
    RouteNotFound = 5,
    InternalError = 6,
    ServiceUnavailable = 7,
    BadRequest = 8,
    Unauthorized = 9,
    Forbidden = 10,
    MethodNotAllowed = 11,
    Conflict = 12,
    PayloadTooLarge = 13,
    UriTooLong = 14,
    UnsupportedMediaType = 15,
    HeaderFieldsTooLarge = 16,
    RateLimited = 17,
    WafBlocked = 18,
    IpBlocked = 19,
    BotBlocked = 20,
    DownstreamIo = 21,
    DownstreamTls = 22,
    SmugglingDetected = 23,
    StreamingViolation = 24,
    FloodDetected = 25,
    NoEndpointsAvailable = 26,
    PoolExhausted = 27,
    PoolAcquisitionTimeout = 28,
    UpstreamDnsFailed = 29,
    UpstreamConnectFailed = 30,
    UpstreamConnectTimeout = 31,
    UpstreamTlsFailed = 32,
    UpstreamStale = 33,
    UpstreamRefused = 34,
    UpstreamIo = 35,
    UpstreamProtocolError = 36,
    InvalidRuntimeConfig = 37,
    PoolKeep = 38,
    PoolStreamCanceled = 39,
    PoolEvict = 40,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusSpec {
    pub name: &'static str,
    pub on_pool_seq: InternalStatus,
    pub on_pool_mux: InternalStatus,
    pub penalize_endpoint: bool,
    pub retry_on_fresh: bool,
    pub close_downstream: bool,
    pub is_server_error: bool,
}

const fn spec(
    name: &'static str,
    on_pool_seq: InternalStatus,
    on_pool_mux: InternalStatus,
    penalize_endpoint: bool,
    retry_on_fresh: bool,
    close_downstream: bool,
    is_server_error: bool,
) -> StatusSpec {
    StatusSpec {
        name,
        on_pool_seq,
        on_pool_mux,
        penalize_endpoint,
        retry_on_fresh,
        close_downstream,
        is_server_error,
    }
}

pub static INTERNAL_STATUS_NAMES: [&str; 41] = [
    "completed",
    "client_canceled",
    "upstream_error",
    "upstream_timeout",
    "request_timeout",
    "route_not_found",
    "internal_error",
    "service_unavailable",
    "bad_request",
    "unauthorized",
    "forbidden",
    "method_not_allowed",
    "conflict",
    "payload_too_large",
    "uri_too_long",
    "unsupported_media_type",
    "header_fields_too_large",
    "rate_limited",
    "waf_blocked",
    "ip_blocked",
    "bot_blocked",
    "downstream_io",
    "downstream_tls",
    "smuggling_detected",
    "streaming_violation",
    "flood_detected",
    "no_endpoints_available",
    "pool_exhausted",
    "pool_acquisition_timeout",
    "upstream_dns_failed",
    "upstream_connect_failed",
    "upstream_connect_timeout",
    "upstream_tls_failed",
    "upstream_stale",
    "upstream_refused",
    "upstream_io",
    "upstream_protocol_error",
    "invalid_runtime_config",
    "pool_keep",
    "pool_stream_canceled",
    "pool_evict",
];

pub static STATUS_SPECS: [StatusSpec; 41] = [
    spec(
        "completed",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "client_canceled",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "upstream_error",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_timeout",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "request_timeout",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "route_not_found",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "internal_error",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        false,
        false,
        true,
        true,
    ),
    spec(
        "service_unavailable",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "bad_request",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "unauthorized",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "forbidden",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "method_not_allowed",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "conflict",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "payload_too_large",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "uri_too_long",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "unsupported_media_type",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "header_fields_too_large",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "rate_limited",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "waf_blocked",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "ip_blocked",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "bot_blocked",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "downstream_io",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "downstream_tls",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "smuggling_detected",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "streaming_violation",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "flood_detected",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "no_endpoints_available",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_exhausted",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_acquisition_timeout",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "upstream_dns_failed",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_connect_failed",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_connect_timeout",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_tls_failed",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_stale",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        false,
        true,
        false,
        true,
    ),
    spec(
        "upstream_refused",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        false,
        true,
        false,
        true,
    ),
    spec(
        "upstream_io",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_protocol_error",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "invalid_runtime_config",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_keep",
        InternalStatus::PoolKeep,
        InternalStatus::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "pool_stream_canceled",
        InternalStatus::PoolEvict,
        InternalStatus::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "pool_evict",
        InternalStatus::PoolEvict,
        InternalStatus::PoolEvict,
        false,
        false,
        false,
        true,
    ),
];

impl InternalStatus {
    pub const COUNT: usize = 41;

    pub const ALL: [Self; 41] = [
        Self::Completed,
        Self::ClientCanceled,
        Self::UpstreamError,
        Self::UpstreamTimeout,
        Self::RequestTimeout,
        Self::RouteNotFound,
        Self::InternalError,
        Self::ServiceUnavailable,
        Self::BadRequest,
        Self::Unauthorized,
        Self::Forbidden,
        Self::MethodNotAllowed,
        Self::Conflict,
        Self::PayloadTooLarge,
        Self::UriTooLong,
        Self::UnsupportedMediaType,
        Self::HeaderFieldsTooLarge,
        Self::RateLimited,
        Self::WafBlocked,
        Self::IpBlocked,
        Self::BotBlocked,
        Self::DownstreamIo,
        Self::DownstreamTls,
        Self::SmugglingDetected,
        Self::StreamingViolation,
        Self::FloodDetected,
        Self::NoEndpointsAvailable,
        Self::PoolExhausted,
        Self::PoolAcquisitionTimeout,
        Self::UpstreamDnsFailed,
        Self::UpstreamConnectFailed,
        Self::UpstreamConnectTimeout,
        Self::UpstreamTlsFailed,
        Self::UpstreamStale,
        Self::UpstreamRefused,
        Self::UpstreamIo,
        Self::UpstreamProtocolError,
        Self::InvalidRuntimeConfig,
        Self::PoolKeep,
        Self::PoolStreamCanceled,
        Self::PoolEvict,
    ];

    #[inline(always)]
    pub const fn from_u8(v: u8) -> Self {
        if (v as usize) < Self::COUNT {
            Self::ALL[v as usize]
        } else {
            Self::Completed
        }
    }

    #[inline(always)]
    pub const fn try_from_u8(v: u8) -> Option<Self> {
        if (v as usize) < Self::COUNT {
            Some(Self::ALL[v as usize])
        } else {
            None
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        for (idx, &canonical) in INTERNAL_STATUS_NAMES.iter().enumerate() {
            if trimmed.eq_ignore_ascii_case(canonical) {
                return Some(Self::ALL[idx]);
            }
        }
        None
    }

    #[inline(always)]
    pub const fn spec(self) -> &'static StatusSpec {
        &STATUS_SPECS[self as usize]
    }

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        INTERNAL_STATUS_NAMES[self as usize]
    }

    #[inline(always)]
    pub const fn as_bytes(self) -> &'static [u8] {
        INTERNAL_STATUS_NAMES[self as usize].as_bytes()
    }

    #[inline(always)]
    pub const fn on_pool_release(self, is_multiplexed: bool) -> Self {
        if is_multiplexed {
            STATUS_SPECS[self as usize].on_pool_mux
        } else {
            STATUS_SPECS[self as usize].on_pool_seq
        }
    }

    #[inline(always)]
    pub const fn penalizes_endpoint(self) -> bool {
        STATUS_SPECS[self as usize].penalize_endpoint
    }

    #[inline(always)]
    pub const fn is_retryable_on_fresh(self) -> bool {
        STATUS_SPECS[self as usize].retry_on_fresh
    }

    #[inline(always)]
    pub const fn should_close_downstream(self) -> bool {
        STATUS_SPECS[self as usize].close_downstream
    }

    #[inline(always)]
    pub const fn is_server_error(self) -> bool {
        STATUS_SPECS[self as usize].is_server_error
    }

    #[inline(always)]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Completed)
    }

    #[inline(always)]
    pub const fn is_aborted(self) -> bool {
        !matches!(self, Self::Completed)
    }
}

impl fmt::Display for InternalStatus {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

const _: () = assert!(InternalStatus::COUNT == INTERNAL_STATUS_NAMES.len());
const _: () = assert!(InternalStatus::COUNT == STATUS_SPECS.len());
const _: () = assert!(InternalStatus::COUNT == InternalStatus::ALL.len());
const _: () = assert!(std::mem::size_of::<InternalStatus>() == 1);

impl TryFrom<u8> for InternalStatus {
    type Error = ();

    #[inline(always)]
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::try_from_u8(value).ok_or(())
    }
}

impl Default for InternalStatus {
    #[inline(always)]
    fn default() -> Self {
        Self::Completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_roundtrip() {
        for i in 0..InternalStatus::COUNT as u8 {
            let s = InternalStatus::from_u8(i);
            assert_eq!(s as u8, i);
            assert_eq!(InternalStatus::ALL[i as usize], s);
            assert_eq!(s.as_str(), INTERNAL_STATUS_NAMES[i as usize]);
            assert_eq!(s.as_str(), STATUS_SPECS[i as usize].name);
            assert_eq!(s.as_bytes(), INTERNAL_STATUS_NAMES[i as usize].as_bytes());
            assert_eq!(InternalStatus::try_from_u8(i), Some(s));
            assert_eq!(InternalStatus::from_name(s.as_str()), Some(s));
            assert_eq!(format!("{s}"), s.as_str());
        }

        assert_eq!(
            InternalStatus::from_u8(InternalStatus::COUNT as u8),
            InternalStatus::Completed
        );
        assert_eq!(InternalStatus::from_u8(255), InternalStatus::Completed);
        assert!(InternalStatus::try_from_u8(InternalStatus::COUNT as u8).is_none());
        assert!(InternalStatus::try_from_u8(255).is_none());
        assert!(InternalStatus::from_name("unknown").is_none());
    }

    #[test]
    fn policy_invariants() {
        assert!(InternalStatus::Completed.is_success());
        assert!(!InternalStatus::Completed.is_aborted());
        assert_eq!(
            InternalStatus::Completed.on_pool_release(false),
            InternalStatus::PoolKeep
        );
        assert_eq!(
            InternalStatus::Completed.on_pool_release(true),
            InternalStatus::PoolKeep
        );

        assert_eq!(
            InternalStatus::ClientCanceled.on_pool_release(false),
            InternalStatus::PoolEvict
        );
        assert_eq!(
            InternalStatus::ClientCanceled.on_pool_release(true),
            InternalStatus::PoolStreamCanceled
        );

        for s in [
            InternalStatus::ClientCanceled,
            InternalStatus::DownstreamIo,
            InternalStatus::BadRequest,
            InternalStatus::WafBlocked,
            InternalStatus::IpBlocked,
            InternalStatus::RateLimited,
        ] {
            assert!(!s.penalizes_endpoint());
            assert!(!s.is_retryable_on_fresh());
            assert!(!s.is_server_error());
        }

        for s in [
            InternalStatus::UpstreamStale,
            InternalStatus::UpstreamRefused,
        ] {
            assert_eq!(s.on_pool_release(false), InternalStatus::PoolEvict);
            assert_eq!(s.on_pool_release(true), InternalStatus::PoolEvict);
            assert!(!s.penalizes_endpoint());
            assert!(s.is_retryable_on_fresh());
            assert!(s.is_server_error());
        }

        for s in [
            InternalStatus::UpstreamConnectFailed,
            InternalStatus::UpstreamConnectTimeout,
            InternalStatus::UpstreamTlsFailed,
            InternalStatus::UpstreamTimeout,
            InternalStatus::UpstreamIo,
            InternalStatus::UpstreamProtocolError,
            InternalStatus::UpstreamError,
        ] {
            assert_eq!(s.on_pool_release(false), InternalStatus::PoolEvict);
            assert_eq!(s.on_pool_release(true), InternalStatus::PoolEvict);
            assert!(s.penalizes_endpoint());
            assert!(!s.is_retryable_on_fresh());
            assert!(s.is_server_error());
        }
    }
}
