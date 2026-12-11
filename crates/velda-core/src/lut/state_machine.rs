use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Reason {
    Ok = 0,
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
pub struct ReasonSpec {
    pub name: &'static str,
    pub on_pool_seq: Reason,
    pub on_pool_mux: Reason,
    pub penalize_endpoint: bool,
    pub retry_on_fresh: bool,
    pub close_downstream: bool,
    pub is_server_error: bool,
}

const fn spec(
    name: &'static str,
    on_pool_seq: Reason,
    on_pool_mux: Reason,
    penalize_endpoint: bool,
    retry_on_fresh: bool,
    close_downstream: bool,
    is_server_error: bool,
) -> ReasonSpec {
    ReasonSpec {
        name,
        on_pool_seq,
        on_pool_mux,
        penalize_endpoint,
        retry_on_fresh,
        close_downstream,
        is_server_error,
    }
}

pub static REASON_NAMES: [&str; 41] = [
    "ok",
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

pub static REASON_SPECS: [ReasonSpec; 41] = [
    spec(
        "ok",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "client_canceled",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "upstream_error",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_timeout",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "request_timeout",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "route_not_found",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "internal_error",
        Reason::PoolEvict,
        Reason::PoolEvict,
        false,
        false,
        true,
        true,
    ),
    spec(
        "service_unavailable",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "bad_request",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "unauthorized",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "forbidden",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "method_not_allowed",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "conflict",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "payload_too_large",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "uri_too_long",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "unsupported_media_type",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "header_fields_too_large",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "rate_limited",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "waf_blocked",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "ip_blocked",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "bot_blocked",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "downstream_io",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "downstream_tls",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "smuggling_detected",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        true,
        false,
    ),
    spec(
        "streaming_violation",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "flood_detected",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "no_endpoints_available",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_exhausted",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_acquisition_timeout",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "upstream_dns_failed",
        Reason::PoolKeep,
        Reason::PoolKeep,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_connect_failed",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_connect_timeout",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_tls_failed",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_stale",
        Reason::PoolEvict,
        Reason::PoolEvict,
        false,
        true,
        false,
        true,
    ),
    spec(
        "upstream_refused",
        Reason::PoolEvict,
        Reason::PoolEvict,
        false,
        true,
        false,
        true,
    ),
    spec(
        "upstream_io",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "upstream_protocol_error",
        Reason::PoolEvict,
        Reason::PoolEvict,
        true,
        false,
        false,
        true,
    ),
    spec(
        "invalid_runtime_config",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        true,
    ),
    spec(
        "pool_keep",
        Reason::PoolKeep,
        Reason::PoolKeep,
        false,
        false,
        false,
        false,
    ),
    spec(
        "pool_stream_canceled",
        Reason::PoolEvict,
        Reason::PoolStreamCanceled,
        false,
        false,
        true,
        false,
    ),
    spec(
        "pool_evict",
        Reason::PoolEvict,
        Reason::PoolEvict,
        false,
        false,
        false,
        true,
    ),
];

impl Reason {
    pub const COUNT: usize = 41;

    pub const ALL: [Self; 41] = [
        Self::Ok,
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
            Self::Ok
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
        for (idx, &canonical) in REASON_NAMES.iter().enumerate() {
            if trimmed.eq_ignore_ascii_case(canonical) {
                return Some(Self::ALL[idx]);
            }
        }
        None
    }

    #[inline(always)]
    pub const fn spec(self) -> &'static ReasonSpec {
        &REASON_SPECS[self as usize]
    }

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        REASON_NAMES[self as usize]
    }

    #[inline(always)]
    pub const fn as_bytes(self) -> &'static [u8] {
        REASON_NAMES[self as usize].as_bytes()
    }

    #[inline(always)]
    pub const fn on_pool_release(self, is_multiplexed: bool) -> Self {
        if is_multiplexed {
            REASON_SPECS[self as usize].on_pool_mux
        } else {
            REASON_SPECS[self as usize].on_pool_seq
        }
    }

    #[inline(always)]
    pub const fn penalizes_endpoint(self) -> bool {
        REASON_SPECS[self as usize].penalize_endpoint
    }

    #[inline(always)]
    pub const fn is_retryable_on_fresh(self) -> bool {
        REASON_SPECS[self as usize].retry_on_fresh
    }

    #[inline(always)]
    pub const fn should_close_downstream(self) -> bool {
        REASON_SPECS[self as usize].close_downstream
    }

    #[inline(always)]
    pub const fn is_server_error(self) -> bool {
        REASON_SPECS[self as usize].is_server_error
    }

    #[inline(always)]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Ok)
    }

    #[inline(always)]
    pub const fn is_aborted(self) -> bool {
        !matches!(self, Self::Ok)
    }
}

impl fmt::Display for Reason {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

const _: () = assert!(Reason::COUNT == REASON_NAMES.len());
const _: () = assert!(Reason::COUNT == REASON_SPECS.len());
const _: () = assert!(Reason::COUNT == Reason::ALL.len());
const _: () = assert!(std::mem::size_of::<Reason>() == 1);

impl TryFrom<u8> for Reason {
    type Error = ();

    #[inline(always)]
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::try_from_u8(value).ok_or(())
    }
}

impl Default for Reason {
    #[inline(always)]
    fn default() -> Self {
        Self::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_roundtrip() {
        for i in 0..Reason::COUNT as u8 {
            let s = Reason::from_u8(i);
            assert_eq!(s as u8, i);
            assert_eq!(Reason::ALL[i as usize], s);
            assert_eq!(s.as_str(), REASON_NAMES[i as usize]);
            assert_eq!(s.as_str(), REASON_SPECS[i as usize].name);
            assert_eq!(s.as_bytes(), REASON_NAMES[i as usize].as_bytes());
            assert_eq!(Reason::try_from_u8(i), Some(s));
            assert_eq!(Reason::from_name(s.as_str()), Some(s));
            assert_eq!(format!("{s}"), s.as_str());
        }

        assert_eq!(Reason::from_u8(Reason::COUNT as u8), Reason::Ok);
        assert_eq!(Reason::from_u8(255), Reason::Ok);
        assert!(Reason::try_from_u8(Reason::COUNT as u8).is_none());
        assert!(Reason::try_from_u8(255).is_none());
        assert!(Reason::from_name("unknown").is_none());
    }

    #[test]
    fn policy_invariants() {
        assert!(Reason::Ok.is_success());
        assert!(!Reason::Ok.is_aborted());
        assert_eq!(Reason::Ok.on_pool_release(false), Reason::PoolKeep);
        assert_eq!(Reason::Ok.on_pool_release(true), Reason::PoolKeep);

        assert_eq!(
            Reason::ClientCanceled.on_pool_release(false),
            Reason::PoolEvict
        );
        assert_eq!(
            Reason::ClientCanceled.on_pool_release(true),
            Reason::PoolStreamCanceled
        );

        for s in [
            Reason::ClientCanceled,
            Reason::DownstreamIo,
            Reason::BadRequest,
            Reason::WafBlocked,
            Reason::IpBlocked,
            Reason::RateLimited,
        ] {
            assert!(!s.penalizes_endpoint());
            assert!(!s.is_retryable_on_fresh());
            assert!(!s.is_server_error());
        }

        for s in [Reason::UpstreamStale, Reason::UpstreamRefused] {
            assert_eq!(s.on_pool_release(false), Reason::PoolEvict);
            assert_eq!(s.on_pool_release(true), Reason::PoolEvict);
            assert!(!s.penalizes_endpoint());
            assert!(s.is_retryable_on_fresh());
            assert!(s.is_server_error());
        }

        for s in [
            Reason::UpstreamConnectFailed,
            Reason::UpstreamConnectTimeout,
            Reason::UpstreamTlsFailed,
            Reason::UpstreamTimeout,
            Reason::UpstreamIo,
            Reason::UpstreamProtocolError,
            Reason::UpstreamError,
        ] {
            assert_eq!(s.on_pool_release(false), Reason::PoolEvict);
            assert_eq!(s.on_pool_release(true), Reason::PoolEvict);
            assert!(s.penalizes_endpoint());
            assert!(!s.is_retryable_on_fresh());
            assert!(s.is_server_error());
        }
    }
}
