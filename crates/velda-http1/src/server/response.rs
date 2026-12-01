//! Ingress Downstream HTTP/1.1 Response Entity and Wire Serializer (RFC 9112).
//!
//! Architectural Perspective (Góc nhìn Ingress):
//! Handles serializing HTTP/1.1 responses and transmitting vectored I/O back to downstream clients.
//! Uses static fast-path status lines, zero-copy streaming, and RFC 9112 framing rules.

use bytes::{BufMut, BytesMut};
use http::header::{CONTENT_LENGTH, HeaderName, HeaderValue};
use http::{StatusCode, Version};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use velda_core::{Body, HeaderWorkspace, L7Response};

use crate::outcome::Http1Outcome;

/// HTTP/1.1 downstream response head metadata.
#[derive(Debug, Clone)]
pub struct Http1ServerResponseHead {
    /// HTTP status code.
    pub status: StatusCode,
    /// HTTP protocol version.
    pub version: Version,
    /// Response headers.
    pub headers: HeaderWorkspace,
}

impl Http1ServerResponseHead {
    /// Creates a new HTTP/1.1 server response head.
    #[inline]
    pub fn new(status: StatusCode, version: Version, headers: HeaderWorkspace) -> Self {
        Self {
            status,
            version,
            headers,
        }
    }
}

/// Downstream protocol-owned HTTP/1.1 response.
#[derive(Debug, Clone)]
pub struct Http1ServerResponse {
    /// Status code.
    pub status: StatusCode,
    /// Protocol version.
    pub version: Version,
    /// Response headers.
    pub headers: HeaderWorkspace,
    /// Response body.
    pub body: Body,
}

impl Http1ServerResponse {
    /// Creates a new HTTP/1.1 server response.
    #[inline]
    pub fn new(status: StatusCode, version: Version, headers: HeaderWorkspace, body: Body) -> Self {
        Self {
            status,
            version,
            headers,
            body,
        }
    }

    /// Fast constructor from raw status code and byte payload.
    #[inline]
    pub fn from_bytes(status: StatusCode, body: Vec<u8>) -> Self {
        let mut headers = HeaderWorkspace::empty(4);
        let mut itoa_buf = itoa::Buffer::new();
        let len_str = itoa_buf.format(body.len());
        if let Ok(len_val) = HeaderValue::from_str(len_str) {
            headers.insert(CONTENT_LENGTH, len_val);
        }
        Self {
            status,
            version: Version::HTTP_11,
            headers,
            body: Body::Bytes(bytes::Bytes::from(body)),
        }
    }

    /// Appends a header using a fluent builder pattern.
    #[inline]
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Constructs an [`Http1ServerResponse`] from a canonical [`L7Response`].
    pub fn from_l7_response(resp: L7Response) -> Self {
        Self {
            status: resp.status,
            version: resp.version,
            headers: resp.headers,
            body: resp.body,
        }
    }
}

#[inline]
pub fn is_connection_close(headers: &HeaderWorkspace) -> bool {
    if !crate::simd::h1_has_bit(headers.proto_mask(), crate::simd::H1_BIT_CONNECTION) {
        return false;
    }
    headers
        .get_prehashed(&crate::simd::H1_KEY_CONNECTION)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.eq_ignore_ascii_case("close"))
}

/// Encodes an HTTP status line with fast-path static byte slices for common status codes.
pub fn encode_status_line(version: Version, status: StatusCode, dst: &mut BytesMut) {
    if version == Version::HTTP_11 {
        match status {
            StatusCode::OK => {
                dst.put_slice(b"HTTP/1.1 200 OK\r\n");
                return;
            }
            StatusCode::CREATED => {
                dst.put_slice(b"HTTP/1.1 201 Created\r\n");
                return;
            }
            StatusCode::ACCEPTED => {
                dst.put_slice(b"HTTP/1.1 202 Accepted\r\n");
                return;
            }
            StatusCode::NO_CONTENT => {
                dst.put_slice(b"HTTP/1.1 204 No Content\r\n");
                return;
            }
            StatusCode::MOVED_PERMANENTLY => {
                dst.put_slice(b"HTTP/1.1 301 Moved Permanently\r\n");
                return;
            }
            StatusCode::FOUND => {
                dst.put_slice(b"HTTP/1.1 302 Found\r\n");
                return;
            }
            StatusCode::NOT_MODIFIED => {
                dst.put_slice(b"HTTP/1.1 304 Not Modified\r\n");
                return;
            }
            StatusCode::BAD_REQUEST => {
                dst.put_slice(b"HTTP/1.1 400 Bad Request\r\n");
                return;
            }
            StatusCode::UNAUTHORIZED => {
                dst.put_slice(b"HTTP/1.1 401 Unauthorized\r\n");
                return;
            }
            StatusCode::FORBIDDEN => {
                dst.put_slice(b"HTTP/1.1 403 Forbidden\r\n");
                return;
            }
            StatusCode::NOT_FOUND => {
                dst.put_slice(b"HTTP/1.1 404 Not Found\r\n");
                return;
            }
            StatusCode::METHOD_NOT_ALLOWED => {
                dst.put_slice(b"HTTP/1.1 405 Method Not Allowed\r\n");
                return;
            }
            StatusCode::PAYLOAD_TOO_LARGE => {
                dst.put_slice(b"HTTP/1.1 413 Payload Too Large\r\n");
                return;
            }
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE => {
                dst.put_slice(b"HTTP/1.1 431 Request Header Fields Too Large\r\n");
                return;
            }
            StatusCode::INTERNAL_SERVER_ERROR => {
                dst.put_slice(b"HTTP/1.1 500 Internal Server Error\r\n");
                return;
            }
            StatusCode::BAD_GATEWAY => {
                dst.put_slice(b"HTTP/1.1 502 Bad Gateway\r\n");
                return;
            }
            StatusCode::SERVICE_UNAVAILABLE => {
                dst.put_slice(b"HTTP/1.1 503 Service Unavailable\r\n");
                return;
            }
            StatusCode::GATEWAY_TIMEOUT => {
                dst.put_slice(b"HTTP/1.1 504 Gateway Timeout\r\n");
                return;
            }
            _ => {}
        }
    }

    match version {
        Version::HTTP_10 => dst.put_slice(b"HTTP/1.0 "),
        _ => dst.put_slice(b"HTTP/1.1 "),
    }
    dst.put_slice(status.as_str().as_bytes());
    dst.put_slice(b" ");
    dst.put_slice(status.canonical_reason().unwrap_or("Unknown").as_bytes());
    dst.put_slice(b"\r\n");
}

/// Optional metadata and connection control directives applied during HTTP/1.1 response head serialization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeadEncodeOptions<'a> {
    pub body_len: Option<usize>,
    pub force_close: bool,
    pub request_id: Option<&'a HeaderValue>,
}

impl<'a> HeadEncodeOptions<'a> {
    pub const fn new() -> Self {
        Self {
            body_len: None,
            force_close: false,
            request_id: None,
        }
    }

    pub const fn with_body_len(mut self, len: Option<usize>) -> Self {
        self.body_len = len;
        self
    }

    pub const fn with_force_close(mut self, force_close: bool) -> Self {
        self.force_close = force_close;
        self
    }

    pub const fn with_request_id(mut self, request_id: Option<&'a HeaderValue>) -> Self {
        self.request_id = request_id;
        self
    }
}

/// Serializes only the HTTP/1.1 response head with Content-Length or without body framing,
/// automatically enforcing the system-wide L7 `x-request-id` header invariant.
///
/// Invariant:
/// - If response headers already contain `x-request-id`, it is written as-is.
/// - If `request_id` is provided and `headers` does not already contain an `x-request-id`,
///   it is serialized directly to the wire buffer without any heap allocations.
#[inline]
pub fn encode_head(
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    opts: HeadEncodeOptions<'_>,
    dst: &mut BytesMut,
) {
    encode_head_with_req_id_bytes(
        version,
        status,
        headers,
        opts.body_len,
        opts.force_close,
        opts.request_id.map(|h| h.as_bytes()),
        dst,
    );
}

#[inline]
pub fn encode_head_with_req_id_bytes(
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    body_len: Option<usize>,
    force_close: bool,
    request_id: Option<&[u8]>,
    dst: &mut BytesMut,
) {
    let extra_req_id_len = if request_id.is_some() { 64 } else { 0 };
    let needed = 128 + headers.len() * 48 + extra_req_id_len;
    crate::server::connection::ensure_io_buf(dst, needed.max(4096));

    encode_status_line(version, status, dst);
    let mut has_conn = false;
    let mut has_req_id = false;
    for (name, val) in headers.iter() {
        if *name == http::header::CONNECTION {
            has_conn = true;
            if force_close {
                dst.put_slice(b"connection: close\r\n");
                continue;
            }
        } else if *name == velda_core::buffer::header::X_REQUEST_ID {
            has_req_id = true;
        }
        dst.put_slice(name.as_str().as_bytes());
        dst.put_slice(b": ");
        dst.put_slice(val.as_bytes());
        dst.put_slice(b"\r\n");
    }

    if force_close && !has_conn {
        dst.put_slice(b"connection: close\r\n");
    }

    // Invariant: L7 Request ID is always serialized to downstream wire buffer
    if !has_req_id && let Some(req_id) = request_id {
        dst.put_slice(b"x-request-id: ");
        dst.put_slice(req_id);
        dst.put_slice(b"\r\n");
    }

    if let Some(len) = body_len
        && (!crate::simd::h1_has_bit(headers.proto_mask(), crate::simd::H1_BIT_CONTENT_LENGTH)
            || (!crate::simd::h1_is_indexed(headers.proto_mask())
                && !headers.contains_prehashed(&crate::simd::H1_KEY_CONTENT_LENGTH)))
        && status != StatusCode::NO_CONTENT
        && status != StatusCode::NOT_MODIFIED
        && !status.is_informational()
    {
        dst.put_slice(b"content-length: ");
        let mut itoa_buf = itoa::Buffer::new();
        dst.put_slice(itoa_buf.format(len).as_bytes());
        dst.put_slice(b"\r\n");
    }

    dst.put_slice(b"\r\n");
}

/// Serializes only the HTTP/1.1 response head with `Transfer-Encoding: chunked`,
/// automatically enforcing the system-wide L7 `x-request-id` header invariant.
#[inline]
pub fn encode_chunked_head(
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    opts: HeadEncodeOptions<'_>,
    dst: &mut BytesMut,
) {
    encode_chunked_head_with_req_id_bytes(
        version,
        status,
        headers,
        opts.force_close,
        opts.request_id.map(|h| h.as_bytes()),
        dst,
    );
}

#[inline]
pub fn encode_chunked_head_with_req_id_bytes(
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    force_close: bool,
    request_id: Option<&[u8]>,
    dst: &mut BytesMut,
) {
    let extra_req_id_len = if request_id.is_some() { 64 } else { 0 };
    let needed = 128 + headers.len() * 48 + extra_req_id_len;
    crate::server::connection::ensure_io_buf(dst, needed.max(4096));

    encode_status_line(version, status, dst);

    let mut has_te = false;
    let mut has_conn = false;
    let mut has_req_id = false;
    for (name, val) in headers.iter() {
        if *name == http::header::CONTENT_LENGTH {
            continue;
        }
        if *name == http::header::TRANSFER_ENCODING {
            has_te = true;
        }
        if *name == http::header::CONNECTION {
            has_conn = true;
            if force_close {
                dst.put_slice(b"connection: close\r\n");
                continue;
            }
        }
        if *name == velda_core::buffer::header::X_REQUEST_ID {
            has_req_id = true;
        }
        dst.put_slice(name.as_str().as_bytes());
        dst.put_slice(b": ");
        dst.put_slice(val.as_bytes());
        dst.put_slice(b"\r\n");
    }

    if force_close && !has_conn {
        dst.put_slice(b"connection: close\r\n");
    }

    // Invariant: L7 Request ID is always serialized to downstream wire buffer
    if !has_req_id && let Some(req_id) = request_id {
        dst.put_slice(b"x-request-id: ");
        dst.put_slice(req_id);
        dst.put_slice(b"\r\n");
    }

    if !has_te {
        dst.put_slice(b"transfer-encoding: chunked\r\n");
    }
    dst.put_slice(b"\r\n");
}

/// Serializes an entire HTTP/1.1 response (head + body) into the destination buffer without heap cloning.
pub fn encode_response(response: &Http1ServerResponse, dst: &mut BytesMut) {
    let body_len = if response.body.is_empty() {
        None
    } else {
        Some(response.body.len())
    };

    encode_head(
        response.version,
        response.status,
        &response.headers,
        HeadEncodeOptions {
            body_len,
            force_close: false,
            request_id: None,
        },
        dst,
    );

    let is_no_body = response.status.is_informational()
        || response.status == StatusCode::NO_CONTENT
        || response.status == StatusCode::NOT_MODIFIED;

    if !is_no_body && !response.body.is_empty() {
        dst.extend_from_slice(response.body.as_slice());
    }
}

/// Serializes and writes HTTP/1.1 response parts directly to the downstream stream.
pub async fn send_parts<W>(
    stream: &mut W,
    write_buf: &mut BytesMut,
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    body: &Body,
    opts: HeadEncodeOptions<'_>,
) -> Result<bool, Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    write_buf.clear();
    let force_close = opts.force_close;
    encode_head(
        version,
        status,
        headers,
        HeadEncodeOptions {
            body_len: Some(body.len()),
            ..opts
        },
        write_buf,
    );

    let is_no_body = status.is_informational()
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED;

    let b_slice = body.as_slice();
    if !is_no_body && !b_slice.is_empty() && b_slice.len() <= 65536 {
        write_buf.extend_from_slice(b_slice);
        stream
            .write_all(write_buf)
            .await
            .map_err(Http1Outcome::Io)?;
        return Ok(force_close || is_connection_close(headers));
    }

    stream
        .write_all(write_buf)
        .await
        .map_err(Http1Outcome::Io)?;

    if !is_no_body && !b_slice.is_empty() {
        stream.write_all(b_slice).await.map_err(Http1Outcome::Io)?;
    }

    Ok(force_close || is_connection_close(headers))
}

/// Serializes and writes only the HTTP/1.1 response head with `Transfer-Encoding: chunked`.
pub async fn send_chunked_head<W>(
    stream: &mut W,
    write_buf: &mut BytesMut,
    version: Version,
    status: StatusCode,
    headers: &HeaderWorkspace,
    opts: HeadEncodeOptions<'_>,
) -> Result<bool, Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    write_buf.clear();
    let force_close = opts.force_close;
    encode_chunked_head(version, status, headers, opts, write_buf);
    stream
        .write_all(write_buf)
        .await
        .map_err(Http1Outcome::Io)?;

    Ok(force_close || is_connection_close(headers))
}

/// Serializes and writes chunked response head coalescing initial body bytes in a single transmission.
pub async fn send_head_coalesced<W>(
    stream: &mut W,
    write_buf: &mut BytesMut,
    head: &Http1ServerResponseHead,
    initial_chunk: Option<&[u8]>,
    is_terminated: bool,
    opts: HeadEncodeOptions<'_>,
) -> Result<bool, Http1Outcome>
where
    W: AsyncWrite + Unpin,
{
    write_buf.clear();
    let force_close = opts.force_close;
    encode_chunked_head(head.version, head.status, &head.headers, opts, write_buf);

    if let Some(chunk) = initial_chunk
        && !chunk.is_empty()
    {
        let mut hex_buf = [0u8; 32];
        let hex_len = crate::wire::format_hex_crlf(chunk.len(), &mut hex_buf);
        let hex_slice = &hex_buf[..hex_len];
        write_buf.reserve(hex_slice.len() + chunk.len() + 2 + if is_terminated { 5 } else { 0 });
        write_buf.put_slice(hex_slice);
        write_buf.put_slice(chunk);
        write_buf.put_slice(b"\r\n");
    }

    if is_terminated {
        write_buf.put_slice(b"0\r\n\r\n");
    }

    stream
        .write_all(write_buf)
        .await
        .map_err(Http1Outcome::Io)?;

    Ok(force_close || is_connection_close(&head.headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_send_parts_matches_encode_response() {
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain"),
        );
        let body = Body::Bytes(bytes::Bytes::from_static(b"hello world"));

        let resp = Http1ServerResponse::new(
            StatusCode::OK,
            Version::HTTP_11,
            headers.clone(),
            body.clone(),
        );
        let mut encoded = BytesMut::new();
        encode_response(&resp, &mut encoded);

        let mut write_buf = BytesMut::new();
        let mut stream = Vec::new();
        let close = send_parts(
            &mut stream,
            &mut write_buf,
            Version::HTTP_11,
            StatusCode::OK,
            &headers,
            &body,
            HeadEncodeOptions::new(),
        )
        .await
        .unwrap();

        assert!(!close);
        assert_eq!(&stream[..], &encoded[..]);
        let text = std::str::from_utf8(&stream).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("content-length: 11\r\n"));
        assert!(text.ends_with("\r\nhello world"));
    }

    #[tokio::test]
    async fn test_send_chunked_head() {
        let headers = HeaderWorkspace::empty(0);
        let mut write_buf = BytesMut::new();
        let mut stream = Vec::new();

        let close = send_chunked_head(
            &mut stream,
            &mut write_buf,
            Version::HTTP_11,
            StatusCode::OK,
            &headers,
            HeadEncodeOptions::new(),
        )
        .await
        .unwrap();

        assert!(!close);
        let text = std::str::from_utf8(&stream).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("transfer-encoding: chunked\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[test]
    fn test_encode_head_with_request_id_injected() {
        let headers = HeaderWorkspace::empty(0);
        let mut dst = BytesMut::new();
        let req_id = HeaderValue::from_static("test-w3c-trace-id-12345");

        encode_head(
            Version::HTTP_11,
            StatusCode::OK,
            &headers,
            HeadEncodeOptions {
                body_len: Some(42),
                force_close: false,
                request_id: Some(&req_id),
            },
            &mut dst,
        );

        let text = std::str::from_utf8(&dst).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("x-request-id: test-w3c-trace-id-12345\r\n"));
        assert!(text.contains("content-length: 42\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
    }

    #[test]
    fn test_encode_head_with_request_id_no_duplicate() {
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(
            velda_core::buffer::header::X_REQUEST_ID,
            HeaderValue::from_static("existing-req-id"),
        );
        let mut dst = BytesMut::new();
        let fallback_req_id = HeaderValue::from_static("fallback-req-id");

        encode_head(
            Version::HTTP_11,
            StatusCode::OK,
            &headers,
            HeadEncodeOptions {
                body_len: None,
                force_close: false,
                request_id: Some(&fallback_req_id),
            },
            &mut dst,
        );

        let text = std::str::from_utf8(&dst).unwrap();
        assert!(text.contains("x-request-id: existing-req-id\r\n"));
        assert!(!text.contains("fallback-req-id"));
        assert_eq!(text.matches("x-request-id:").count(), 1);
    }

    #[test]
    fn test_encode_chunked_head_with_request_id() {
        let headers = HeaderWorkspace::empty(0);
        let mut dst = BytesMut::new();
        let req_id = HeaderValue::from_static("trace-chunked-999");

        encode_chunked_head(
            Version::HTTP_11,
            StatusCode::CREATED,
            &headers,
            HeadEncodeOptions {
                body_len: None,
                force_close: false,
                request_id: Some(&req_id),
            },
            &mut dst,
        );

        let text = std::str::from_utf8(&dst).unwrap();
        assert!(text.starts_with("HTTP/1.1 201 Created\r\n"));
        assert!(text.contains("transfer-encoding: chunked\r\n"));
        assert!(text.contains("x-request-id: trace-chunked-999\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
    }
}
