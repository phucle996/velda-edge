use std::sync::Arc;

use bytes::Bytes;
use http::{Method, Uri, Version};

use crate::buffer::header::HeaderWorkspace;
use crate::buffer::slab::PayloadSlabLease;
use crate::context::RequestState;

#[derive(Clone)]
pub enum Body {
    Empty,
    Slab {
        lease: Arc<PayloadSlabLease>,
        len: usize,
    },
    Bytes(Bytes),
}

impl Default for Body {
    #[inline(always)]
    fn default() -> Self {
        Self::Empty
    }
}

impl Body {
    #[inline]
    pub fn from_slab(lease: PayloadSlabLease, len: usize) -> Self {
        Self::Slab {
            lease: Arc::new(lease),
            len,
        }
    }

    #[inline]
    pub fn from_bytes(bytes: impl Into<Bytes>) -> Self {
        Self::Bytes(bytes.into())
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Slab { len, .. } => *len == 0,
            Self::Bytes(b) => b.is_empty(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Slab { len, .. } => *len,
            Self::Bytes(b) => b.len(),
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Empty => &[],
            Self::Slab { lease, len } => &lease[..*len],
            Self::Bytes(b) => b.as_ref(),
        }
    }

    #[inline]
    pub fn to_bytes(&self) -> Bytes {
        match self {
            Self::Empty => Bytes::new(),
            Self::Slab { lease, len } => Bytes::copy_from_slice(&lease[..*len]),
            Self::Bytes(b) => b.clone(),
        }
    }
}

impl std::ops::Deref for Body {
    type Target = [u8];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl AsRef<[u8]> for Body {
    #[inline(always)]
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl PartialEq for Body {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Body {}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "Body::Empty"),
            Self::Slab { len, .. } => write!(f, "Body::Slab({len} bytes)"),
            Self::Bytes(b) => write!(f, "Body::Bytes({} bytes)", b.len()),
        }
    }
}

impl From<Bytes> for Body {
    #[inline]
    fn from(b: Bytes) -> Self {
        Self::Bytes(b)
    }
}

impl From<&'static [u8]> for Body {
    #[inline]
    fn from(s: &'static [u8]) -> Self {
        Self::Bytes(Bytes::from_static(s))
    }
}

impl From<Vec<u8>> for Body {
    #[inline]
    fn from(v: Vec<u8>) -> Self {
        Self::Bytes(Bytes::from(v))
    }
}

impl From<String> for Body {
    #[inline]
    fn from(s: String) -> Self {
        Self::Bytes(Bytes::from(s.into_bytes()))
    }
}

impl From<&'static str> for Body {
    #[inline]
    fn from(s: &'static str) -> Self {
        Self::Bytes(Bytes::from_static(s.as_bytes()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct L7Request {
    pub method: Method,
    pub uri: Uri,
    pub version: Version,
    pub headers: HeaderWorkspace,
    pub body: Body,
    pub ingress_time_nanos: u64,
    pub state: RequestState,
}

impl L7Request {
    #[inline]
    pub fn new(
        method: Method,
        uri: Uri,
        version: Version,
        headers: impl Into<HeaderWorkspace>,
        body: Body,
    ) -> Self {
        let headers = headers.into();
        let ingress_time_nanos = headers.ingress_time_nanos;
        let state_method = crate::lut::HttpMethod::from_http_method(&method);
        Self {
            method,
            uri,
            version,
            headers,
            body,
            ingress_time_nanos,
            state: RequestState::default().with_method(state_method),
        }
    }

    #[inline(always)]
    pub fn ingress_time_sec(&self) -> u64 {
        self.ingress_time_nanos / 1_000_000_000
    }
}
