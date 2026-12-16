use http::Uri;

use crate::outcome::Http3Outcome;

#[inline]
pub fn normalize_path(uri: &mut Uri) -> Result<(), Http3Outcome> {
    let path = uri.path();
    if is_clean_path(path.as_bytes()) {
        return Ok(());
    }

    let normalized = normalize_path_cold(path)?;
    let mut parts = uri.clone().into_parts();
    let new_pq = match parts.path_and_query {
        Some(ref pq) => {
            if let Some(q) = pq.query() {
                format!("{normalized}?{q}").parse::<http::uri::PathAndQuery>()
            } else {
                normalized.parse::<http::uri::PathAndQuery>()
            }
        }
        None => normalized.parse::<http::uri::PathAndQuery>(),
    }
    .map_err(|e| Http3Outcome::InvalidPath(e.to_string()))?;

    parts.path_and_query = Some(new_pq);
    *uri = Uri::from_parts(parts).map_err(|e| Http3Outcome::InvalidPath(e.to_string()))?;
    Ok(())
}

#[inline(always)]
pub fn is_clean_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes[0] != b'/' {
        return false;
    }
    let mut bad_char_mask: u8 = 0;
    let mut bad_slash_mask: u8 = 0;
    let mut prev = b'/';

    for &b in &bytes[1..] {
        bad_char_mask |= ((b == 0) | (b == b'\\') | (b == b'%')) as u8;
        bad_slash_mask |= ((prev == b'/') & ((b == b'/') | (b == b'.'))) as u8;
        prev = b;
    }

    (bad_char_mask | bad_slash_mask) == 0
}

#[cold]
#[inline(never)]
fn normalize_path_cold(path: &str) -> Result<String, Http3Outcome> {
    let bytes = path.as_bytes();
    if bytes.contains(&b'\0') {
        return Err(Http3Outcome::InvalidPath(
            "Prohibited null byte in URI path".into(),
        ));
    }

    let mut decoded = String::with_capacity(bytes.len() + 1);
    if !path.starts_with('/') {
        decoded.push('/');
    }

    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            decoded.push('/');
            i += 1;
        } else if b == b'%' && i + 2 < bytes.len() {
            let h1 = bytes[i + 1];
            let h2 = bytes[i + 2];
            match (hex_val(h1), hex_val(h2)) {
                (Some(v1), Some(v2)) => {
                    let byte = (v1 << 4) | v2;
                    if byte == 0 {
                        return Err(Http3Outcome::InvalidPath(
                            "Prohibited null byte in URI path".into(),
                        ));
                    }
                    match byte {
                        b'.' => decoded.push('.'),
                        b'/' | b'\\' => decoded.push('/'),
                        _ => {
                            decoded.push('%');
                            decoded.push(h1 as char);
                            decoded.push(h2 as char);
                        }
                    }
                    i += 3;
                }
                _ => {
                    decoded.push('%');
                    i += 1;
                }
            }
        } else {
            decoded.push(b as char);
            i += 1;
        }
    }

    let mut segments: Vec<&str> = Vec::with_capacity(8);
    for seg in decoded.split('/') {
        let base = seg.split(';').next().unwrap_or(seg);
        if seg.contains(';') && matches!(base, "." | "..") {
            return Err(Http3Outcome::InvalidPath(
                "Prohibited dot-segment matrix parameter in URI path".into(),
            ));
        }
        match seg {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(Http3Outcome::InvalidPath(
                        "Root breakout attempt in URI path".into(),
                    ));
                }
            }
            s => segments.push(s),
        }
    }

    let mut result = String::with_capacity(decoded.len());
    if segments.is_empty() {
        result.push('/');
    } else {
        for seg in segments {
            result.push('/');
            result.push_str(seg);
        }
    }

    Ok(result)
}

#[inline(always)]
const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_path_cases() {
        let mut clean: Uri = "/api/v1/users".parse().unwrap();
        assert!(normalize_path(&mut clean).is_ok());
        assert_eq!(clean.path(), "/api/v1/users");

        let mut encoded: Uri = "/api//v1/%2e%2e/v2/users?page=1".parse().unwrap();
        assert!(normalize_path(&mut encoded).is_ok());
        assert_eq!(encoded.path(), "/api/v2/users");
        assert_eq!(encoded.query(), Some("page=1"));

        for invalid in ["/api/v1/%00/users", "/../../etc/passwd"] {
            let mut uri: Uri = invalid.parse().unwrap();
            assert!(normalize_path(&mut uri).is_err());
        }
    }
}
