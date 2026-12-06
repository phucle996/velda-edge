use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use velda_core::{HeaderWorkspace, InternalStatus, L7Response};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum GrpcStatus {
    Ok = 0,
    Cancelled = 1,
    Unknown = 2,
    InvalidArgument = 3,
    DeadlineExceeded = 4,
    NotFound = 5,
    AlreadyExists = 6,
    PermissionDenied = 7,
    ResourceExhausted = 8,
    FailedPrecondition = 9,
    Aborted = 10,
    OutOfRange = 11,
    Unimplemented = 12,
    Internal = 13,
    Unavailable = 14,
    DataLoss = 15,
    Unauthenticated = 16,
}

pub static GRPC_STATUS_NAMES: [&str; 17] = [
    "OK",
    "CANCELLED",
    "UNKNOWN",
    "INVALID_ARGUMENT",
    "DEADLINE_EXCEEDED",
    "NOT_FOUND",
    "ALREADY_EXISTS",
    "PERMISSION_DENIED",
    "RESOURCE_EXHAUSTED",
    "FAILED_PRECONDITION",
    "ABORTED",
    "OUT_OF_RANGE",
    "UNIMPLEMENTED",
    "INTERNAL",
    "UNAVAILABLE",
    "DATA_LOSS",
    "UNAUTHENTICATED",
];

pub static GRPC_STATUS_CODE_STRINGS: [&str; 17] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
];

const GRPC_STATUS_NAME: HeaderName = HeaderName::from_static("grpc-status");
const GRPC_MESSAGE_NAME: HeaderName = HeaderName::from_static("grpc-message");
const APPLICATION_GRPC_VALUE: HeaderValue = HeaderValue::from_static("application/grpc");

static GRPC_STATUS_HEADER_VALUES: [HeaderValue; 17] = {
    use std::mem::MaybeUninit;
    let mut arr: [MaybeUninit<HeaderValue>; 17] = [const { MaybeUninit::uninit() }; 17];
    let mut i = 0;
    while i < 17 {
        arr[i].write(HeaderValue::from_static(GRPC_STATUS_CODE_STRINGS[i]));
        i += 1;
    }
    // SAFETY: All 17 slots [0..17] are initialized above prior to transmuting.
    unsafe { std::mem::transmute::<[MaybeUninit<HeaderValue>; 17], [HeaderValue; 17]>(arr) }
};

static INTERNAL_STATUS_GRPC_MESSAGES: [&str; InternalStatus::COUNT] = [
    "OK",
    "Client Closed Request",
    "Bad Gateway",
    "Gateway Timeout",
    "Request Timeout",
    "Not Found",
    "Internal Server Error",
    "Service Unavailable",
    "Bad Request",
    "Unauthorized",
    "Forbidden",
    "Method Not Allowed",
    "Conflict",
    "Payload Too Large",
    "URI Too Long",
    "Unsupported Media Type",
    "Request Header Fields Too Large",
    "Too Many Requests",
    "Forbidden",
    "Forbidden",
    "Forbidden",
    "Cancelled",
    "Cancelled",
    "Bad Request",
    "Bad Request",
    "Too Many Requests",
    "Service Unavailable",
    "Service Unavailable",
    "Service Unavailable",
    "Bad Gateway",
    "Bad Gateway",
    "Gateway Timeout",
    "Bad Gateway",
    "Bad Gateway",
    "Bad Gateway",
    "Bad Gateway",
    "Bad Gateway",
    "Internal Server Error",
    "OK",
    "Cancelled",
    "Service Unavailable",
];

impl GrpcStatus {
    pub const COUNT: usize = 17;

    pub const ALL: [Self; 17] = [
        Self::Ok,
        Self::Cancelled,
        Self::Unknown,
        Self::InvalidArgument,
        Self::DeadlineExceeded,
        Self::NotFound,
        Self::AlreadyExists,
        Self::PermissionDenied,
        Self::ResourceExhausted,
        Self::FailedPrecondition,
        Self::Aborted,
        Self::OutOfRange,
        Self::Unimplemented,
        Self::Internal,
        Self::Unavailable,
        Self::DataLoss,
        Self::Unauthenticated,
    ];

    #[inline(always)]
    pub const fn from_wire_u32(code: u32) -> Self {
        if code <= 16 {
            Self::ALL[code as usize]
        } else {
            Self::Unknown
        }
    }

    #[inline(always)]
    pub const fn from_u8(v: u8) -> Self {
        Self::from_wire_u32(v as u32)
    }

    #[inline(always)]
    pub const fn from_code(code: u32) -> Self {
        Self::from_wire_u32(code)
    }

    #[inline(always)]
    pub const fn code(self) -> u8 {
        self as u8
    }

    #[inline(always)]
    pub const fn code_str(self) -> &'static str {
        GRPC_STATUS_CODE_STRINGS[self as usize]
    }

    #[inline(always)]
    pub fn code_header_value(self) -> HeaderValue {
        GRPC_STATUS_HEADER_VALUES[self as usize].clone()
    }

    #[inline(always)]
    pub const fn name(self) -> &'static str {
        GRPC_STATUS_NAMES[self as usize]
    }

    #[inline]
    pub const fn from_internal_status(status: InternalStatus) -> Self {
        match status {
            InternalStatus::Completed | InternalStatus::PoolKeep => Self::Ok,
            InternalStatus::ClientCanceled
            | InternalStatus::DownstreamIo
            | InternalStatus::DownstreamTls
            | InternalStatus::PoolStreamCanceled => Self::Cancelled,
            InternalStatus::UpstreamError
            | InternalStatus::ServiceUnavailable
            | InternalStatus::NoEndpointsAvailable
            | InternalStatus::PoolExhausted
            | InternalStatus::PoolAcquisitionTimeout
            | InternalStatus::UpstreamDnsFailed
            | InternalStatus::UpstreamConnectFailed
            | InternalStatus::UpstreamTlsFailed
            | InternalStatus::UpstreamStale
            | InternalStatus::UpstreamRefused
            | InternalStatus::UpstreamIo
            | InternalStatus::UpstreamProtocolError
            | InternalStatus::PoolEvict => Self::Unavailable,
            InternalStatus::UpstreamTimeout
            | InternalStatus::UpstreamConnectTimeout
            | InternalStatus::RequestTimeout => Self::DeadlineExceeded,
            InternalStatus::RouteNotFound => Self::NotFound,
            InternalStatus::InternalError | InternalStatus::InvalidRuntimeConfig => Self::Internal,
            InternalStatus::BadRequest
            | InternalStatus::Conflict
            | InternalStatus::UriTooLong
            | InternalStatus::UnsupportedMediaType
            | InternalStatus::HeaderFieldsTooLarge
            | InternalStatus::SmugglingDetected
            | InternalStatus::StreamingViolation => Self::InvalidArgument,
            InternalStatus::Unauthorized => Self::Unauthenticated,
            InternalStatus::Forbidden
            | InternalStatus::WafBlocked
            | InternalStatus::IpBlocked
            | InternalStatus::BotBlocked => Self::PermissionDenied,
            InternalStatus::MethodNotAllowed => Self::Unimplemented,
            InternalStatus::PayloadTooLarge
            | InternalStatus::RateLimited
            | InternalStatus::FloodDetected => Self::ResourceExhausted,
        }
    }

    #[inline(always)]
    pub const fn internal_status_message(status: InternalStatus) -> &'static str {
        INTERNAL_STATUS_GRPC_MESSAGES[status as usize]
    }

    #[inline]
    pub fn from_http_status(status: StatusCode) -> Self {
        match status.as_u16() {
            200 => Self::Ok,
            400 => Self::Internal,
            401 => Self::Unauthenticated,
            403 => Self::PermissionDenied,
            404 => Self::Unimplemented,
            429 | 502 | 503 | 504 => Self::Unavailable,
            _ => Self::Unknown,
        }
    }

    pub fn to_trailer_workspace(self, message: Option<&str>) -> HeaderWorkspace {
        let mut ws = HeaderWorkspace::empty(2);
        ws.insert(GRPC_STATUS_NAME, self.code_header_value());
        if let Some(val) = message.and_then(|m| HeaderValue::from_str(m).ok()) {
            ws.insert(GRPC_MESSAGE_NAME, val);
        }
        ws
    }

    pub fn to_l7_response(self, message: Option<&str>) -> L7Response {
        let mut resp = L7Response::empty(StatusCode::OK)
            .with_header(CONTENT_TYPE, APPLICATION_GRPC_VALUE)
            .with_header(GRPC_STATUS_NAME, self.code_header_value());

        if let Some(val) = message.and_then(|m| HeaderValue::from_str(m).ok()) {
            resp = resp.with_header(GRPC_MESSAGE_NAME, val);
        }
        resp
    }
}

const _: () = assert!(std::mem::size_of::<GrpcStatus>() == 1);
