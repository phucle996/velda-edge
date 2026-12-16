use std::hash::Hasher;

use http::header::HeaderName;
use rustc_hash::FxHasher;
use velda_core::HeaderWorkspace;
use velda_core::lut::HttpMethod;
use velda_core::memory::header::{HeaderKey, X_REQUEST_ID};

use crate::http_cache::constants::X_CACHE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledKeyHeader {
    pub canonical_name: Box<str>,
    pub key: HeaderKey,
}

pub fn compile_key_headers(header_names: &[String]) -> Result<Box<[CompiledKeyHeader]>, String> {
    let mut compiled = Vec::with_capacity(header_names.len());
    for raw in header_names {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        let hdr_name = HeaderName::from_bytes(lower.as_bytes())
            .map_err(|e| format!("invalid header name '{raw}': {e}"))?;
        let key = HeaderKey::from_name(hdr_name);
        compiled.push(CompiledKeyHeader {
            canonical_name: lower.into_boxed_str(),
            key,
        });
    }
    compiled.sort_unstable_by(|a, b| a.canonical_name.cmp(&b.canonical_name));
    compiled.dedup_by(|a, b| a.canonical_name == b.canonical_name);
    Ok(compiled.into_boxed_slice())
}

#[inline]
pub fn hash_route_request(
    route_id: u16,
    method: HttpMethod,
    uri: &http::Uri,
    headers: &HeaderWorkspace,
    key_headers: &[CompiledKeyHeader],
) -> u64 {
    static BOOT_SALT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let salt = *BOOT_SALT.get_or_init(|| {
        let mut raw = [0u8; 8];
        let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut raw);
        u64::from_le_bytes(raw) | 1
    });

    let mut hasher = FxHasher::default();
    hasher.write_u64(salt);
    hasher.write_u16(route_id);
    hasher.write_u8(method as u8);
    hasher.write_u8(0xff);

    if let Some(host) = headers
        .get(http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| uri.host())
    {
        for b in host.as_bytes() {
            hasher.write_u8(b.to_ascii_lowercase());
        }
    }
    hasher.write_u8(0xfe);
    hasher.write(uri.path().as_bytes());
    hasher.write_u8(0xfd);
    if let Some(q) = uri.query() {
        hasher.write(q.as_bytes());
    }
    hasher.write_u8(0xfc);

    for hdr in key_headers {
        hasher.write(hdr.canonical_name.as_bytes());
        hasher.write_u8(b'=');
        if let Some(val) = headers
            .get_prehashed(&hdr.key)
            .and_then(|v| v.to_str().ok())
        {
            hasher.write_u8(1);
            hasher.write(val.as_bytes());
        } else {
            hasher.write_u8(0);
        }
        hasher.write_u8(b'|');
    }

    hasher.finish()
}

pub fn filter_cacheable_headers(headers: &HeaderWorkspace) -> HeaderWorkspace {
    use http::header::{
        CONNECTION, PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, SET_COOKIE, TE, TRAILER,
        TRANSFER_ENCODING, UPGRADE,
    };

    let mut filtered = headers.clone();
    filtered.remove(SET_COOKIE);
    filtered.remove(CONNECTION);
    filtered.remove(TRANSFER_ENCODING);
    filtered.remove(UPGRADE);
    filtered.remove(TRAILER);
    filtered.remove(TE);
    filtered.remove(PROXY_AUTHENTICATE);
    filtered.remove(PROXY_AUTHORIZATION);
    filtered.remove(&X_REQUEST_ID);
    filtered.remove(&X_CACHE);

    filtered
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn hash_key() {
        let h_ab = compile_key_headers(&["X-Tenant-ID".into(), "X-User-ID".into()]).unwrap();
        let h_ba = compile_key_headers(&["x-user-id".into(), "x-tenant-id".into()]).unwrap();

        let mut ws1 = HeaderWorkspace::new(4);
        ws1.insert("x-tenant-id", HeaderValue::from_static("acme"));
        ws1.insert("x-user-id", HeaderValue::from_static("u42"));

        let u1 = http::Uri::from_static("/users/1");
        let u2 = http::Uri::from_static("/users/2");
        assert_eq!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ab),
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ba)
        );
        assert_ne!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ab),
            hash_route_request(7, HttpMethod::Get, &u2, &ws1, &h_ab)
        );

        assert_ne!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ab),
            hash_route_request(8, HttpMethod::Get, &u1, &ws1, &h_ab)
        );

        assert_ne!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ab),
            hash_route_request(7, HttpMethod::Head, &u1, &ws1, &h_ab)
        );

        let mut ws2 = HeaderWorkspace::new(4);
        ws2.insert("x-tenant-id", HeaderValue::from_static("acme"));
        ws2.insert("x-user-id", HeaderValue::from_static("u99"));
        assert_ne!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws1, &h_ab),
            hash_route_request(7, HttpMethod::Get, &u1, &ws2, &h_ab)
        );

        let ws_missing = HeaderWorkspace::new(2);
        let mut ws_empty = HeaderWorkspace::new(2);
        ws_empty.insert("x-tenant-id", HeaderValue::from_static(""));
        assert_ne!(
            hash_route_request(7, HttpMethod::Get, &u1, &ws_missing, &h_ab),
            hash_route_request(7, HttpMethod::Get, &u1, &ws_empty, &h_ab)
        );
    }
}
