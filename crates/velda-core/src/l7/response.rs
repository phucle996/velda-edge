use http::{StatusCode, Version};

use super::request::Body;
use crate::memory::header::HeaderWorkspace;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct L7Response {
    pub status: StatusCode,
    pub version: Version,
    pub headers: HeaderWorkspace,
    pub body: Body,
}

impl L7Response {
    #[inline]
    pub fn new(
        status: StatusCode,
        version: Version,
        headers: impl Into<HeaderWorkspace>,
        body: Body,
    ) -> Self {
        Self {
            status,
            version,
            headers: headers.into(),
            body,
        }
    }

    #[inline]
    pub fn empty(status: StatusCode) -> Self {
        Self {
            status,
            version: Version::HTTP_11,
            headers: HeaderWorkspace::default(),
            body: Body::Empty,
        }
    }

    #[inline]
    pub fn from_bytes(status: StatusCode, bytes: impl Into<bytes::Bytes>) -> Self {
        Self {
            status,
            version: Version::HTTP_11,
            headers: HeaderWorkspace::default(),
            body: Body::Bytes(bytes.into()),
        }
    }

    #[inline]
    pub fn from_page(status: StatusCode, page: crate::memory::SealedPage) -> Self {
        Self {
            status,
            version: Version::HTTP_11,
            headers: HeaderWorkspace::default(),
            body: Body::from_page(page),
        }
    }

    #[inline]
    pub fn from_region(
        status: StatusCode,
        region: crate::memory::ContiguousRegion,
        len: usize,
    ) -> Self {
        Self {
            status,
            version: Version::HTTP_11,
            headers: HeaderWorkspace::default(),
            body: Body::from_region(region, len),
        }
    }

    #[inline]
    pub fn with_headers(mut self, headers: impl Into<HeaderWorkspace>) -> Self {
        self.headers = headers.into();
        self
    }

    #[inline]
    pub fn with_header(mut self, name: http::header::HeaderName, value: http::HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;
    use http::header::CONTENT_TYPE;

    #[test]
    fn l7_response_constructors() {
        let empty_404 = L7Response::empty(StatusCode::NOT_FOUND);
        assert_eq!(empty_404.status, StatusCode::NOT_FOUND);
        assert!(empty_404.body.is_empty());

        let ok_json = L7Response::from_bytes(StatusCode::OK, b"{\"status\":\"ok\"}".to_vec())
            .with_header(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        assert_eq!(ok_json.status, StatusCode::OK);
        assert!(!ok_json.body.is_empty());
        assert_eq!(
            ok_json.headers.get(CONTENT_TYPE).unwrap(),
            "application/json"
        );
    }
}
