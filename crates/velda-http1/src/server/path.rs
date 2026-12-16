use http::Uri;

use crate::outcome::Http1Outcome;

pub fn normalize_path(uri: &mut Uri) -> Result<(), Http1Outcome> {
    let path = uri.path();
    if is_clean_path(path.as_bytes()) {
        return Ok(());
    }

    let normalized = normalize_path_cold(path)?;
    let mut parts = uri.clone().into_parts();
    let new_pq = match parts.path_and_query {
        Some(ref pq) => {
            if let Some(q) = pq.query() {
                format!("{normalized}?{q}")
                    .parse::<http::uri::PathAndQuery>()
                    .map_err(|e| Http1Outcome::InvalidUri(e.to_string()))?
            } else {
                normalized
                    .parse::<http::uri::PathAndQuery>()
                    .map_err(|e| Http1Outcome::InvalidUri(e.to_string()))?
            }
        }
        None => normalized
            .parse::<http::uri::PathAndQuery>()
            .map_err(|e| Http1Outcome::InvalidUri(e.to_string()))?,
    };
    parts.path_and_query = Some(new_pq);
    *uri = http::Uri::from_parts(parts).map_err(|e| Http1Outcome::InvalidUri(e.to_string()))?;

    Ok(())
}

#[inline(always)]
fn is_clean_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes[0] != b'/' {
        return false;
    }

    if memchr::memchr3(b'\0', b'\\', b'%', bytes).is_some() {
        return false;
    }

    if memchr::memmem::find(bytes, b"//").is_some() || memchr::memmem::find(bytes, b"/.").is_some()
    {
        return false;
    }

    true
}

#[inline(never)]
fn normalize_path_cold(path: &str) -> Result<String, Http1Outcome> {
    let bytes = path.as_bytes();
    if bytes.contains(&b'\0') {
        return Err(Http1Outcome::InvalidUri(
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
                        return Err(Http1Outcome::InvalidUri(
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

    let mut stack: Vec<&str> = Vec::new();
    for seg in decoded.split('/') {
        let base = seg.split(';').next().unwrap_or(seg);
        if seg.contains(';') && matches!(base, "." | "..") {
            return Err(Http1Outcome::InvalidUri(
                "Prohibited dot-segment matrix parameter in URI path".into(),
            ));
        }
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(Http1Outcome::InvalidUri(
                        "Root breakout attempt in URI path".into(),
                    ));
                }
            }
            s => stack.push(s),
        }
    }

    if stack.is_empty() {
        Ok("/".into())
    } else {
        let mut res = String::with_capacity(decoded.len());
        for s in stack {
            res.push('/');
            res.push_str(s);
        }
        Ok(res)
    }
}

#[inline(always)]
fn hex_val(b: u8) -> Option<u8> {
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

        let mut traversal: Uri = "/api//v1/%2e%2e/v2/users?page=1".parse().unwrap();
        assert!(normalize_path(&mut traversal).is_ok());
        assert_eq!(traversal.path(), "/api/v2/users");
        assert_eq!(traversal.query(), Some("page=1"));

        let mut breakout: Uri = "/../../etc/passwd".parse().unwrap();
        assert!(normalize_path(&mut breakout).is_err());

        let mut null_byte: Uri = "/api/v1/%00/admin".parse().unwrap();
        assert!(normalize_path(&mut null_byte).is_err());
    }
}
