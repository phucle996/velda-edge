use bytes::{Buf, BytesMut};
use http::{Uri, Version};
use velda_core::{Body, HeaderWorkspace, HttpMethod};

use crate::config::Http1Config;
use crate::outcome::Http1Outcome;
use crate::wire::{cold_parse_error, parse_chunked_body};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Http1BodyFraming {
    Empty,
    ContentLength(usize),
    Chunked,
}

#[derive(Debug, Clone)]
pub struct Http1ServerRequestHead {
    pub uri: Uri,
    pub headers: HeaderWorkspace,
    pub method: HttpMethod,
    pub version: Version,
}

const _: () = assert!(std::mem::size_of::<Http1ServerRequestHead>() == 144);

impl Http1ServerRequestHead {
    #[inline]
    pub fn new(
        method: impl Into<HttpMethod>,
        uri: Uri,
        version: Version,
        headers: HeaderWorkspace,
    ) -> Self {
        Self {
            uri,
            headers,
            method: method.into(),
            version,
        }
    }

    #[inline]
    pub fn is_expect_100_continue(&self) -> bool {
        if !crate::simd::h1_has_bit(self.headers.proto_mask(), crate::simd::H1_BIT_EXPECT) {
            return false;
        }
        self.headers
            .get_prehashed(&crate::simd::H1_KEY_EXPECT)
            .and_then(|val| val.to_str().ok())
            .is_some_and(|s| s.eq_ignore_ascii_case("100-continue"))
    }
}

#[derive(Debug, Clone)]
pub struct Http1ServerRequest {
    pub uri: Uri,
    pub headers: HeaderWorkspace,
    pub body: Body,
    pub method: HttpMethod,
    pub version: Version,
}

impl Http1ServerRequest {
    #[inline]
    pub fn new(
        method: impl Into<HttpMethod>,
        uri: Uri,
        version: Version,
        headers: HeaderWorkspace,
        body: Body,
    ) -> Self {
        Self {
            uri,
            headers,
            body,
            method: method.into(),
            version,
        }
    }
}

fn parse_request_head(
    data: &[u8],
    config: &Http1Config,
    enrich: Option<crate::simd::H1IngressEnrich<'_>>,
) -> Result<Option<(Http1ServerRequestHead, Http1BodyFraming, usize)>, Http1Outcome> {
    if data.is_empty() {
        return Ok(None);
    }

    let Some((crlf_pos, headers_offset)) = crate::simd::find_crlf_line_end(data)? else {
        if data.len() > config.max_header_size {
            return Err(Http1Outcome::HeaderTooLarge(data.len()));
        }
        return Ok(None);
    };

    if crlf_pos > config.max_header_size {
        return Err(Http1Outcome::HeaderTooLarge(crlf_pos));
    }

    let line = &data[..crlf_pos];
    let Some(sp1) = line.iter().position(|&b| b == b' ') else {
        return Err(cold_parse_error("Invalid HTTP request line"));
    };
    let method_bytes = &line[..sp1];
    if method_bytes.is_empty() {
        return Err(cold_parse_error("Missing HTTP method"));
    }

    let rest = &line[sp1 + 1..];
    let Some(sp2_rel) = rest.iter().position(|&b| b == b' ') else {
        return Err(cold_parse_error("Invalid HTTP request line"));
    };
    let target_bytes = &rest[..sp2_rel];
    let version_bytes = &rest[sp2_rel + 1..];

    let method = HttpMethod::from_bytes_strict(method_bytes).ok_or_else(|| {
        Http1Outcome::InvalidMethod(String::from_utf8_lossy(method_bytes).into_owned())
    })?;

    let path_str = crate::simd::validate_request_target_bytes(target_bytes)?;
    let uri = match path_str {
        "/" => Uri::from_static("/"),
        "/plain" => Uri::from_static("/plain"),
        "/tls12" => Uri::from_static("/tls12"),
        "/tls13" => Uri::from_static("/tls13"),
        "/h2c" => Uri::from_static("/h2c"),
        "/h2" => Uri::from_static("/h2"),
        "/h3" => Uri::from_static("/h3"),
        "/ping" => Uri::from_static("/ping"),
        "/health" => Uri::from_static("/health"),
        "/metrics" => Uri::from_static("/metrics"),
        "/upload" => Uri::from_static("/upload"),
        "/stream" => Uri::from_static("/stream"),
        "/api" => Uri::from_static("/api"),
        "/favicon.ico" => Uri::from_static("/favicon.ico"),
        s => s
            .parse::<Uri>()
            .map_err(|e| Http1Outcome::InvalidUri(e.to_string()))?,
    };

    let version = match version_bytes {
        b"HTTP/1.1" => Version::HTTP_11,
        b"HTTP/1.0" => Version::HTTP_10,
        _ => {
            if version_bytes.len() == 8
                && version_bytes.starts_with(b"HTTP/1.")
                && version_bytes[7].is_ascii_digit()
            {
                let minor = version_bytes[7] - b'0';
                return Err(cold_parse_error(format!("Unsupported HTTP/1.{minor}")));
            }
            return Err(cold_parse_error("Invalid HTTP version in request line"));
        }
    };

    let Some(mut parsed) =
        crate::simd::parse_headers_into_workspace(data, headers_offset, config, false, enrich)?
    else {
        return Ok(None);
    };

    if version == Version::HTTP_11 && parsed.host_count == 0 {
        return Err(cold_parse_error("Missing Host header in HTTP/1.1 request"));
    }
    if uri.scheme().is_none() && uri.authority().is_some() && method != HttpMethod::Connect {
        return Err(Http1Outcome::InvalidUri(
            "Authority-form request target is only valid for CONNECT".into(),
        ));
    }
    if uri.scheme().is_some()
        && let (Some(auth), Some(host_val)) = (uri.authority(), parsed.host_header.as_ref())
        && let Ok(host_str) = host_val.to_str()
        && !auth.as_str().eq_ignore_ascii_case(host_str)
    {
        return Err(crate::wire::cold_smuggling_error(
            "Absolute-form URI authority mismatches Host header",
        ));
    }

    if enrich.is_some()
        && let Some(hv) = parsed
            .host_header
            .take()
            .or_else(|| uri.host().and_then(|h| http::HeaderValue::from_str(h).ok()))
    {
        parsed.workspace.push_prehashed(
            crate::simd::KEY_X_FORWARDED_HOST,
            crate::simd::X_FORWARDED_HOST,
            hv,
        );
    }

    let framing = if parsed.is_chunked {
        Http1BodyFraming::Chunked
    } else if let Some(len) = parsed.content_length {
        if len == 0 {
            Http1BodyFraming::Empty
        } else {
            Http1BodyFraming::ContentLength(len)
        }
    } else {
        Http1BodyFraming::Empty
    };

    let head = Http1ServerRequestHead::new(method, uri, version, parsed.workspace);
    Ok(Some((head, framing, parsed.total_head_len)))
}

pub fn decode_request_head(
    buf: &mut BytesMut,
    config: &Http1Config,
    enrich: Option<crate::simd::H1IngressEnrich<'_>>,
) -> Result<Option<(Http1ServerRequestHead, Http1BodyFraming)>, Http1Outcome> {
    if let Some((head, framing, header_len)) = parse_request_head(buf.as_ref(), config, enrich)? {
        buf.advance(header_len);
        Ok(Some((head, framing)))
    } else {
        Ok(None)
    }
}

pub fn decode_body(
    buf: &mut BytesMut,
    framing: Http1BodyFraming,
    config: &Http1Config,
) -> Result<Option<Body>, Http1Outcome> {
    match framing {
        Http1BodyFraming::Empty => Ok(Some(Body::Empty)),
        Http1BodyFraming::ContentLength(body_len) => {
            if body_len > config.max_body_size {
                return Err(Http1Outcome::PayloadTooLarge(body_len));
            }
            if buf.len() < body_len {
                return Ok(None);
            }
            let body = if body_len > 0 {
                Body::Bytes(buf.split_to(body_len).freeze())
            } else {
                Body::Empty
            };
            Ok(Some(body))
        }
        Http1BodyFraming::Chunked => {
            if buf.len() > config.max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(buf.len()));
            }
            match parse_chunked_body(buf.as_ref(), config.max_body_size)? {
                Some((consumed_wire, body)) => {
                    buf.advance(consumed_wire);
                    Ok(Some(body))
                }
                None => Ok(None),
            }
        }
    }
}

pub fn decode_request(
    buf: &mut BytesMut,
    config: &Http1Config,
) -> Result<Option<Http1ServerRequest>, Http1Outcome> {
    if buf.is_empty() {
        return Ok(None);
    }
    let Some((head, framing, header_len)) = parse_request_head(buf.as_ref(), config, None)? else {
        return Ok(None);
    };

    match framing {
        Http1BodyFraming::Empty => {
            buf.advance(header_len);
            Ok(Some(Http1ServerRequest {
                method: head.method,
                uri: head.uri,
                version: head.version,
                headers: head.headers,
                body: Body::Empty,
            }))
        }
        Http1BodyFraming::ContentLength(body_len) => {
            if body_len > config.max_body_size {
                return Err(Http1Outcome::PayloadTooLarge(body_len));
            }
            let total_len = header_len + body_len;
            if buf.len() < total_len {
                return Ok(None);
            }
            buf.advance(header_len);
            let body = if body_len > 0 {
                Body::Bytes(buf.split_to(body_len).freeze())
            } else {
                Body::Empty
            };
            Ok(Some(Http1ServerRequest {
                method: head.method,
                uri: head.uri,
                version: head.version,
                headers: head.headers,
                body,
            }))
        }
        Http1BodyFraming::Chunked => {
            let chunked_slice = &buf[header_len..];
            if chunked_slice.len() > config.max_body_size.saturating_add(4096) {
                return Err(Http1Outcome::PayloadTooLarge(chunked_slice.len()));
            }
            match parse_chunked_body(chunked_slice, config.max_body_size)? {
                Some((consumed_wire, body)) => {
                    buf.advance(header_len + consumed_wire);
                    Ok(Some(Http1ServerRequest {
                        method: head.method,
                        uri: head.uri,
                        version: head.version,
                        headers: head.headers,
                        body,
                    }))
                }
                None => Ok(None),
            }
        }
    }
}
