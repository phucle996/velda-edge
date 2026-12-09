use std::fmt;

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
    Propfind = 10,
    Proppatch = 11,
    Mkcol = 12,
    Copy = 13,
    Move = 14,
    Lock = 15,
    Unlock = 16,
    Report = 17,
    Search = 18,
    Mkcalendar = 19,
    Bind = 20,
    Unbind = 21,
    Rebind = 22,
    Orderpatch = 23,
    Purge = 24,
}

pub static HTTP_METHOD_NAMES: [&str; 25] = [
    "NONE",
    "GET",
    "POST",
    "PUT",
    "DELETE",
    "HEAD",
    "OPTIONS",
    "PATCH",
    "CONNECT",
    "TRACE",
    "PROPFIND",
    "PROPPATCH",
    "MKCOL",
    "COPY",
    "MOVE",
    "LOCK",
    "UNLOCK",
    "REPORT",
    "SEARCH",
    "MKCALENDAR",
    "BIND",
    "UNBIND",
    "REBIND",
    "ORDERPATCH",
    "PURGE",
];

impl HttpMethod {
    pub const COUNT: usize = 25;

    pub const GET: Self = Self::Get;
    pub const POST: Self = Self::Post;
    pub const PUT: Self = Self::Put;
    pub const DELETE: Self = Self::Delete;
    pub const HEAD: Self = Self::Head;
    pub const OPTIONS: Self = Self::Options;
    pub const PATCH: Self = Self::Patch;
    pub const CONNECT: Self = Self::Connect;
    pub const TRACE: Self = Self::Trace;
    pub const PROPFIND: Self = Self::Propfind;
    pub const PROPPATCH: Self = Self::Proppatch;
    pub const MKCOL: Self = Self::Mkcol;
    pub const COPY: Self = Self::Copy;
    pub const MOVE: Self = Self::Move;
    pub const LOCK: Self = Self::Lock;
    pub const UNLOCK: Self = Self::Unlock;
    pub const REPORT: Self = Self::Report;
    pub const SEARCH: Self = Self::Search;
    pub const MKCALENDAR: Self = Self::Mkcalendar;
    pub const BIND: Self = Self::Bind;
    pub const UNBIND: Self = Self::Unbind;
    pub const REBIND: Self = Self::Rebind;
    pub const ORDERPATCH: Self = Self::Orderpatch;
    pub const PURGE: Self = Self::Purge;

    pub const ALL: [Self; 25] = [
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
        Self::Propfind,
        Self::Proppatch,
        Self::Mkcol,
        Self::Copy,
        Self::Move,
        Self::Lock,
        Self::Unlock,
        Self::Report,
        Self::Search,
        Self::Mkcalendar,
        Self::Bind,
        Self::Unbind,
        Self::Rebind,
        Self::Orderpatch,
        Self::Purge,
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
        match b {
            b"GET" => Self::Get,
            b"POST" => Self::Post,
            b"PUT" => Self::Put,
            b"DELETE" => Self::Delete,
            b"HEAD" => Self::Head,
            b"OPTIONS" => Self::Options,
            b"PATCH" => Self::Patch,
            b"CONNECT" => Self::Connect,
            b"TRACE" => Self::Trace,
            b"PROPFIND" => Self::Propfind,
            b"PROPPATCH" => Self::Proppatch,
            b"MKCOL" => Self::Mkcol,
            b"COPY" => Self::Copy,
            b"MOVE" => Self::Move,
            b"LOCK" => Self::Lock,
            b"UNLOCK" => Self::Unlock,
            b"REPORT" => Self::Report,
            b"SEARCH" => Self::Search,
            b"MKCALENDAR" => Self::Mkcalendar,
            b"BIND" => Self::Bind,
            b"UNBIND" => Self::Unbind,
            b"REBIND" => Self::Rebind,
            b"ORDERPATCH" => Self::Orderpatch,
            b"PURGE" => Self::Purge,
            _ => Self::Unknown,
        }
    }

    #[inline]
    pub fn from_bytes_strict(b: &[u8]) -> Option<Self> {
        match Self::from_bytes(b) {
            Self::Unknown => None,
            m => Some(m),
        }
    }

    #[inline]
    pub fn from_str_ascii_case(s: &str) -> Self {
        let mut buf = [0u8; 16];
        let raw = s.as_bytes();
        if raw.is_empty() || raw.len() > buf.len() {
            return Self::Unknown;
        }
        let mut i = 0;
        while i < raw.len() {
            buf[i] = raw[i].to_ascii_uppercase();
            i += 1;
        }
        Self::from_bytes(&buf[..raw.len()])
    }

    #[inline(always)]
    pub fn from_http_method(m: &http::Method) -> Self {
        Self::from_bytes(m.as_str().as_bytes())
    }

    #[inline]
    pub fn to_http_method(self) -> http::Method {
        match self {
            Self::Get => http::Method::GET,
            Self::Post => http::Method::POST,
            Self::Put => http::Method::PUT,
            Self::Delete => http::Method::DELETE,
            Self::Head => http::Method::HEAD,
            Self::Options => http::Method::OPTIONS,
            Self::Patch => http::Method::PATCH,
            Self::Connect => http::Method::CONNECT,
            Self::Trace => http::Method::TRACE,
            other => http::Method::from_bytes(other.as_bytes()).unwrap_or(http::Method::GET),
        }
    }

    #[inline(always)]
    pub const fn is_safe(self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::Head
                | Self::Options
                | Self::Trace
                | Self::Propfind
                | Self::Report
                | Self::Search
        )
    }

    #[inline(always)]
    pub const fn is_idempotent(self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::Head
                | Self::Put
                | Self::Delete
                | Self::Options
                | Self::Trace
                | Self::Propfind
                | Self::Proppatch
                | Self::Mkcol
                | Self::Copy
                | Self::Move
                | Self::Unlock
                | Self::Report
                | Self::Search
                | Self::Mkcalendar
                | Self::Bind
                | Self::Unbind
                | Self::Rebind
                | Self::Orderpatch
                | Self::Purge
        )
    }

    #[inline(always)]
    pub const fn is_mutation(self) -> bool {
        matches!(
            self,
            Self::Post
                | Self::Put
                | Self::Delete
                | Self::Patch
                | Self::Proppatch
                | Self::Mkcol
                | Self::Copy
                | Self::Move
                | Self::Lock
                | Self::Unlock
                | Self::Mkcalendar
                | Self::Bind
                | Self::Unbind
                | Self::Rebind
                | Self::Orderpatch
                | Self::Purge
        )
    }
}

const _: () = assert!(HttpMethod::COUNT == HTTP_METHOD_NAMES.len());
const _: () = assert!(HttpMethod::COUNT == HttpMethod::ALL.len());
const _: () = assert!(std::mem::size_of::<HttpMethod>() == 1);

impl fmt::Display for HttpMethod {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AsRef<str> for HttpMethod {
    #[inline(always)]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<http::Method> for HttpMethod {
    #[inline(always)]
    fn from(m: http::Method) -> Self {
        Self::from_http_method(&m)
    }
}

impl From<&http::Method> for HttpMethod {
    #[inline(always)]
    fn from(m: &http::Method) -> Self {
        Self::from_http_method(m)
    }
}

impl PartialEq<http::Method> for HttpMethod {
    #[inline(always)]
    fn eq(&self, other: &http::Method) -> bool {
        *self != Self::Unknown && self.as_str() == other.as_str()
    }
}

impl PartialEq<HttpMethod> for http::Method {
    #[inline(always)]
    fn eq(&self, other: &HttpMethod) -> bool {
        *other != HttpMethod::Unknown && self.as_str() == other.as_str()
    }
}

impl PartialEq<&str> for HttpMethod {
    #[inline(always)]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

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
        for i in 0..(HttpMethod::COUNT as u8) {
            let m = HttpMethod::from_u8(i);
            assert_eq!(m as u8, i);
            assert_eq!(HttpMethod::ALL[i as usize], m);
            assert_eq!(HTTP_METHOD_NAMES[i as usize], m.as_str());
            assert_eq!(HttpMethod::try_from_u8(i), Some(m));
        }
        assert_eq!(
            HttpMethod::from_u8(HttpMethod::COUNT as u8),
            HttpMethod::Unknown
        );
        assert_eq!(HttpMethod::from_u8(255), HttpMethod::Unknown);
        assert!(HttpMethod::try_from_u8(HttpMethod::COUNT as u8).is_none());
        assert!(HttpMethod::try_from_u8(255).is_none());
    }

    #[test]
    fn from_bytes_strict_rfc() {
        assert_eq!(HttpMethod::from_bytes(b"GET"), HttpMethod::Get);
        assert_eq!(HttpMethod::from_bytes(b"POST"), HttpMethod::Post);
        assert_eq!(HttpMethod::from_bytes(b"PROPFIND"), HttpMethod::Propfind);
        assert_eq!(HttpMethod::from_bytes(b"MKCOL"), HttpMethod::Mkcol);
        assert_eq!(HttpMethod::from_bytes(b"PURGE"), HttpMethod::Purge);
        assert_eq!(HttpMethod::from_bytes(b"get"), HttpMethod::Unknown);
        assert_eq!(HttpMethod::from_bytes(b"OPTIZZZ"), HttpMethod::Unknown);
        assert_eq!(HttpMethod::from_bytes(b"CONNXXX"), HttpMethod::Unknown);
        assert_eq!(HttpMethod::from_bytes(b"CUSTOM"), HttpMethod::Unknown);
        assert_eq!(HttpMethod::from_str_ascii_case("purge"), HttpMethod::Purge);
    }

    #[test]
    fn semantics() {
        assert!(HttpMethod::Get.is_safe());
        assert!(HttpMethod::Propfind.is_safe());
        assert!(!HttpMethod::Post.is_safe());
        assert!(HttpMethod::Purge.is_idempotent());
        assert!(HttpMethod::Mkcol.is_mutation());
        assert!(!HttpMethod::Get.is_mutation());
    }
}
