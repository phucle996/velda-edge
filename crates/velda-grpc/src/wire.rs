use http::HeaderName;
use http::header::HeaderValue;

pub struct GrpcWire;

impl GrpcWire {
    pub const CONTENT_TYPE: &'static str = "application/grpc";

    pub const CONTENT_TYPE_VALUE: HeaderValue = HeaderValue::from_static(Self::CONTENT_TYPE);

    pub const CONTENT_TYPE_PROTO: &'static str = "application/grpc+proto";

    pub const CONTENT_TYPE_PROTO_VALUE: HeaderValue =
        HeaderValue::from_static(Self::CONTENT_TYPE_PROTO);

    pub const STATUS_HEADER: &'static str = "grpc-status";

    pub const STATUS_NAME: HeaderName = HeaderName::from_static(Self::STATUS_HEADER);

    pub const MESSAGE_HEADER: &'static str = "grpc-message";

    pub const MESSAGE_NAME: HeaderName = HeaderName::from_static(Self::MESSAGE_HEADER);

    pub const ENCODING_HEADER: &'static str = "grpc-encoding";

    pub const ENCODING_NAME: HeaderName = HeaderName::from_static(Self::ENCODING_HEADER);

    pub const ACCEPT_ENCODING_HEADER: &'static str = "grpc-accept-encoding";

    pub const ACCEPT_ENCODING_NAME: HeaderName =
        HeaderName::from_static(Self::ACCEPT_ENCODING_HEADER);

    pub const TIMEOUT_HEADER: &'static str = "grpc-timeout";

    pub const TIMEOUT_NAME: HeaderName = HeaderName::from_static(Self::TIMEOUT_HEADER);

    pub const TE_HEADER: &'static str = "te";

    pub const TE_TRAILERS: &'static str = "trailers";

    pub const TE_TRAILERS_VALUE: HeaderValue = HeaderValue::from_static(Self::TE_TRAILERS);

    pub const REQUEST_ID_HEADER: &'static str = "x-request-id";

    pub const REQUEST_ID_NAME: HeaderName = HeaderName::from_static(Self::REQUEST_ID_HEADER);

    pub fn parse_grpc_timeout(val: &str) -> Option<std::time::Duration> {
        let val = val.trim();
        if val.is_empty() || val.len() > 9 {
            return None;
        }
        let (num_part, unit_part) = val.split_at(val.len() - 1);
        let num: u64 = num_part.parse().ok()?;
        let unit = unit_part.chars().next()?;
        match unit {
            'H' => Some(std::time::Duration::from_secs(num.checked_mul(3600)?)),
            'M' => Some(std::time::Duration::from_secs(num.checked_mul(60)?)),
            'S' => Some(std::time::Duration::from_secs(num)),
            'm' => Some(std::time::Duration::from_millis(num)),
            'u' => Some(std::time::Duration::from_micros(num)),
            'n' => Some(std::time::Duration::from_nanos(num)),
            _ => None,
        }
    }

    pub fn format_grpc_timeout(duration: std::time::Duration) -> String {
        let millis = duration.as_millis();
        if millis == 0 {
            let nanos = duration.as_nanos();
            if nanos > 0 && nanos <= 99_999_999 {
                return format!("{nanos}n");
            }
            return "0m".to_string();
        }
        if millis.is_multiple_of(1000) {
            let secs = duration.as_secs();
            if secs <= 99_999_999 {
                return format!("{secs}S");
            }
        }
        if millis <= 99_999_999 {
            format!("{millis}m")
        } else {
            let secs = duration.as_secs();
            format!("{secs}S")
        }
    }

    #[cold]
    pub fn prepare_rejection_headers(
        headers: &mut velda_core::HeaderWorkspace,
        status: crate::GrpcStatus,
        message: Option<&str>,
    ) {
        use velda_core::HeaderKey;

        const KEY_CONTENT_TYPE: HeaderKey = HeaderKey::from_static("content-type");
        const KEY_GRPC_STATUS: HeaderKey = HeaderKey::from_static(GrpcWire::STATUS_HEADER);
        const KEY_GRPC_MESSAGE: HeaderKey = HeaderKey::from_static(GrpcWire::MESSAGE_HEADER);

        headers.retain_bypass_only();
        headers.insert_prehashed(&KEY_CONTENT_TYPE, Self::CONTENT_TYPE_VALUE);
        headers.insert_prehashed(&KEY_GRPC_STATUS, status.code_header_value());
        if let Some(msg) = message
            && let Ok(val) = HeaderValue::from_str(msg)
        {
            headers.insert_prehashed(&KEY_GRPC_MESSAGE, val);
        }
    }

    #[cold]
    pub fn prepare_status_headers(
        headers: &mut velda_core::HeaderWorkspace,
        internal: velda_core::InternalStatus,
    ) -> crate::GrpcStatus {
        let grpc_status = crate::GrpcStatus::from_internal_status(internal);
        let msg = crate::GrpcStatus::internal_status_message(internal);
        Self::prepare_rejection_headers(headers, grpc_status, Some(msg));
        grpc_status
    }
}

pub const X_REQUEST_ID: HeaderName = GrpcWire::REQUEST_ID_NAME;

pub const GRPC_PROTO_TAG_MASK: u32 = 0xE000_0000;
pub const GRPC_BIT_INDEXED: u32 = velda_core::buffer::header::PROTO_MASK_INDEXED | (3 << 29);
pub const GRPC_BIT_HOST: u32 = 1 << 0;
pub const GRPC_BIT_CONNECTION: u32 = 1 << 1;
pub const GRPC_BIT_KEEP_ALIVE: u32 = 1 << 2;
pub const GRPC_BIT_PROXY_CONNECTION: u32 = 1 << 3;
pub const GRPC_BIT_TRANSFER_ENCODING: u32 = 1 << 4;
pub const GRPC_BIT_UPGRADE: u32 = 1 << 5;
pub const GRPC_BIT_TE: u32 = 1 << 6;
pub const GRPC_BIT_CONTENT_TYPE: u32 = 1 << 7;
pub const GRPC_BIT_USER_AGENT: u32 = 1 << 8;
pub const GRPC_BIT_X_REQUEST_ID: u32 = 1 << 9;

pub const GRPC_DISALLOWED_MASK: u32 = GRPC_BIT_CONNECTION
    | GRPC_BIT_KEEP_ALIVE
    | GRPC_BIT_PROXY_CONNECTION
    | GRPC_BIT_TRANSFER_ENCODING
    | GRPC_BIT_UPGRADE
    | GRPC_BIT_TE;

pub const GRPC_KEY_HOST: velda_core::HeaderKey = velda_core::HeaderKey::from_static("host");
pub const GRPC_KEY_CONTENT_TYPE: velda_core::HeaderKey =
    velda_core::HeaderKey::from_static("content-type");
pub const GRPC_KEY_USER_AGENT: velda_core::HeaderKey =
    velda_core::HeaderKey::from_static("user-agent");
pub const GRPC_KEY_X_REQUEST_ID: velda_core::HeaderKey =
    velda_core::HeaderKey::from_static("x-request-id");

#[inline(always)]
pub const fn grpc_is_indexed(mask: u32) -> bool {
    (mask & GRPC_PROTO_TAG_MASK) == GRPC_BIT_INDEXED
}

#[inline(always)]
pub const fn grpc_has_bit(mask: u32, bit: u32) -> bool {
    !grpc_is_indexed(mask) || (mask & bit) != 0
}

#[inline(always)]
const fn eq_ignore_ascii_case_const(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i].to_ascii_lowercase() != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline(always)]
pub const fn grpc_bit_for_name_bytes(name: &[u8]) -> u32 {
    match name.len() {
        2 if eq_ignore_ascii_case_const(name, b"te") => GRPC_BIT_TE,
        4 if eq_ignore_ascii_case_const(name, b"host") => GRPC_BIT_HOST,
        7 if eq_ignore_ascii_case_const(name, b"upgrade") => GRPC_BIT_UPGRADE,
        10 => {
            if eq_ignore_ascii_case_const(name, b"connection") {
                GRPC_BIT_CONNECTION
            } else if eq_ignore_ascii_case_const(name, b"keep-alive") {
                GRPC_BIT_KEEP_ALIVE
            } else if eq_ignore_ascii_case_const(name, b"user-agent") {
                GRPC_BIT_USER_AGENT
            } else {
                0
            }
        }
        12 => {
            if eq_ignore_ascii_case_const(name, b"content-type") {
                GRPC_BIT_CONTENT_TYPE
            } else if eq_ignore_ascii_case_const(name, b"x-request-id") {
                GRPC_BIT_X_REQUEST_ID
            } else {
                0
            }
        }
        16 if eq_ignore_ascii_case_const(name, b"proxy-connection") => GRPC_BIT_PROXY_CONNECTION,
        17 if eq_ignore_ascii_case_const(name, b"transfer-encoding") => GRPC_BIT_TRANSFER_ENCODING,
        _ => 0,
    }
}

#[inline]
pub fn is_disallowed_hop_by_hop_header(name: &HeaderName, val: &HeaderValue) -> bool {
    let s = name.as_str();
    match s.len() {
        2 if *name == http::header::TE => !val
            .to_str()
            .is_ok_and(|v| v.trim().eq_ignore_ascii_case("trailers")),
        7 => *name == http::header::UPGRADE,
        10 => *name == http::header::CONNECTION || s == "keep-alive",
        16 => s == "proxy-connection",
        17 => *name == http::header::TRANSFER_ENCODING,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_grpc_timeout_parsing_and_formatting() {
        assert_eq!(
            GrpcWire::parse_grpc_timeout("10S"),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            GrpcWire::parse_grpc_timeout("500m"),
            Some(Duration::from_millis(500))
        );
        assert_eq!(
            GrpcWire::parse_grpc_timeout("2H"),
            Some(Duration::from_secs(7200))
        );
        assert_eq!(
            GrpcWire::parse_grpc_timeout("15M"),
            Some(Duration::from_secs(900))
        );
        assert_eq!(
            GrpcWire::parse_grpc_timeout("100u"),
            Some(Duration::from_micros(100))
        );
        assert_eq!(
            GrpcWire::parse_grpc_timeout("50n"),
            Some(Duration::from_nanos(50))
        );

        assert_eq!(GrpcWire::parse_grpc_timeout(""), None);
        assert_eq!(GrpcWire::parse_grpc_timeout("invalid"), None);
        assert_eq!(GrpcWire::parse_grpc_timeout("100X"), None);

        assert_eq!(
            GrpcWire::format_grpc_timeout(Duration::from_millis(500)),
            "500m"
        );
        assert_eq!(
            GrpcWire::format_grpc_timeout(Duration::from_secs(10)),
            "10S"
        );
    }

    #[test]
    fn test_prepare_rejection_headers_retains_bypass_and_stamps_grpc_trailers() {
        let mut ws = velda_core::HeaderWorkspace::new(32);
        let req_id_str = ws.request_id().to_str().unwrap().to_string();
        ws.insert(
            http::header::HOST,
            HeaderValue::from_static("grpc.example.com"),
        );
        ws.insert(
            http::header::USER_AGENT,
            HeaderValue::from_static("grpc-go/1.64"),
        );

        GrpcWire::prepare_rejection_headers(
            &mut ws,
            crate::GrpcStatus::ResourceExhausted,
            Some("quota exceeded"),
        );

        assert!(!ws.contains_key(http::header::HOST));
        assert!(!ws.contains_key(http::header::USER_AGENT));
        assert_eq!(
            ws.get(&velda_core::HeaderWorkspace::X_REQUEST_ID).unwrap(),
            req_id_str.as_str()
        );
        assert_eq!(
            ws.get(http::header::CONTENT_TYPE).unwrap(),
            "application/grpc"
        );
        assert_eq!(ws.get("grpc-status").unwrap(), "8");
        assert_eq!(ws.get("grpc-message").unwrap(), "quota exceeded");
    }
}
