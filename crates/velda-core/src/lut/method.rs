use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum HttpMethod {
    Unknown = 0,
    Get = 1,
    Post = 2,
    Put = 3,
    Delete = 4,
    Head = 5,
    Options = 6,
    Patch = 7,
    Connect = 8,
    Trace = 9,
}

pub static HTTP_METHOD_NAMES: [&str; 10] = [
    "NONE", "GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "PATCH", "CONNECT", "TRACE",
];

impl HttpMethod {
    pub const COUNT: usize = 10;

    pub const ALL: [Self; 10] = [
        Self::Unknown,
        Self::Get,
        Self::Post,
        Self::Put,
        Self::Delete,
        Self::Head,
        Self::Options,
        Self::Patch,
        Self::Connect,
        Self::Trace,
    ];

    #[inline(always)]
    pub const fn from_u8(v: u8) -> Self {
        if (v as usize) < Self::COUNT {
            Self::ALL[v as usize]
        } else {
            Self::Unknown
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

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        HTTP_METHOD_NAMES[self as usize]
    }

    #[inline(always)]
    pub const fn as_bytes(self) -> &'static [u8] {
        HTTP_METHOD_NAMES[self as usize].as_bytes()
    }

    #[inline(always)]
    pub const fn from_bytes(b: &[u8]) -> Self {
        match b.len() {
            3 => match (b[0], b[1], b[2]) {
                (b'G', b'E', b'T') | (b'g', b'e', b't') => Self::Get,
                (b'P', b'U', b'T') | (b'p', b'u', b't') => Self::Put,
                _ => Self::Unknown,
            },
            4 => match (b[0], b[1], b[2], b[3]) {
                (b'P', b'O', b'S', b'T') | (b'p', b'o', b's', b't') => Self::Post,
                (b'H', b'E', b'A', b'D') | (b'h', b'e', b'a', b'd') => Self::Head,
                _ => Self::Unknown,
            },
            5 => match (b[0], b[1], b[2], b[3], b[4]) {
                (b'P', b'A', b'T', b'C', b'H') | (b'p', b'a', b't', b'c', b'h') => Self::Patch,
                (b'T', b'R', b'A', b'C', b'E') | (b't', b'r', b'a', b'c', b'e') => Self::Trace,
                _ => Self::Unknown,
            },
            6 => match (b[0], b[1], b[2], b[3], b[4], b[5]) {
                (b'D', b'E', b'L', b'E', b'T', b'E') | (b'd', b'e', b'l', b'e', b't', b'e') => {
                    Self::Delete
                }
                _ => Self::Unknown,
            },
            7 => match (b[0], b[1], b[2], b[3]) {
                (b'O', b'P', b'T', b'I') | (b'o', b'p', b't', b'i') => Self::Options,
                (b'C', b'O', b'N', b'N') | (b'c', b'o', b'n', b'n') => Self::Connect,
                _ => Self::Unknown,
            },
            _ => Self::Unknown,
        }
    }

    #[inline(always)]
    pub fn from_http_method(m: &http::Method) -> Self {
        Self::from_bytes(m.as_str().as_bytes())
    }

    #[inline(always)]
    pub const fn is_safe(self) -> bool {
        matches!(self, Self::Get | Self::Head | Self::Options | Self::Trace)
    }

    #[inline(always)]
    pub const fn is_idempotent(self) -> bool {
        matches!(
            self,
            Self::Get | Self::Head | Self::Put | Self::Delete | Self::Options | Self::Trace
        )
    }

    #[inline(always)]
    pub const fn is_mutation(self) -> bool {
        matches!(self, Self::Post | Self::Put | Self::Delete | Self::Patch)
    }
}

const _: () = assert!(HttpMethod::COUNT == HTTP_METHOD_NAMES.len());
const _: () = assert!(HttpMethod::COUNT == HttpMethod::ALL.len());
const _: () = assert!(std::mem::size_of::<HttpMethod>() == 1);

impl TryFrom<u8> for HttpMethod {
    type Error = u8;

    #[inline(always)]
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        Self::try_from_u8(v).ok_or(v)
    }
}

impl Default for HttpMethod {
    #[inline(always)]
    fn default() -> Self {
        Self::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_roundtrip() {
        for i in 0..10u8 {
            let m = HttpMethod::from_u8(i);
            assert_eq!(m as u8, i);
            assert_eq!(HttpMethod::ALL[i as usize], m);
            assert_eq!(HTTP_METHOD_NAMES[i as usize], m.as_str());
            assert_eq!(HttpMethod::try_from_u8(i), Some(m));
        }
        assert_eq!(HttpMethod::from_u8(10), HttpMethod::Unknown);
        assert_eq!(HttpMethod::from_u8(255), HttpMethod::Unknown);
        assert!(HttpMethod::try_from_u8(10).is_none());
        assert!(HttpMethod::try_from_u8(255).is_none());
    }

    #[test]
    fn from_bytes() {
        assert_eq!(HttpMethod::from_bytes(b"GET"), HttpMethod::Get);
        assert_eq!(HttpMethod::from_bytes(b"get"), HttpMethod::Get);
        assert_eq!(HttpMethod::from_bytes(b"POST"), HttpMethod::Post);
        assert_eq!(HttpMethod::from_bytes(b"PUT"), HttpMethod::Put);
        assert_eq!(HttpMethod::from_bytes(b"DELETE"), HttpMethod::Delete);
        assert_eq!(HttpMethod::from_bytes(b"HEAD"), HttpMethod::Head);
        assert_eq!(HttpMethod::from_bytes(b"OPTIONS"), HttpMethod::Options);
        assert_eq!(HttpMethod::from_bytes(b"PATCH"), HttpMethod::Patch);
        assert_eq!(HttpMethod::from_bytes(b"CONNECT"), HttpMethod::Connect);
        assert_eq!(HttpMethod::from_bytes(b"TRACE"), HttpMethod::Trace);
        assert_eq!(HttpMethod::from_bytes(b"CUSTOM"), HttpMethod::Unknown);
    }

    #[test]
    fn semantics() {
        assert!(HttpMethod::Get.is_safe());
        assert!(HttpMethod::Head.is_safe());
        assert!(!HttpMethod::Post.is_safe());

        assert!(HttpMethod::Get.is_idempotent());
        assert!(HttpMethod::Delete.is_idempotent());
        assert!(!HttpMethod::Post.is_idempotent());

        assert!(HttpMethod::Post.is_mutation());
        assert!(HttpMethod::Put.is_mutation());
        assert!(HttpMethod::Delete.is_mutation());
        assert!(HttpMethod::Patch.is_mutation());
        assert!(!HttpMethod::Get.is_mutation());
    }
}
