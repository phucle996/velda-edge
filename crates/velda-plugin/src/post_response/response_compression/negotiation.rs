use http::HeaderValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompressionAlgorithm {
    Gzip,
    Deflate,
    Brotli,
    Zstd,
}

impl CompressionAlgorithm {
    pub fn from_token(token: &str) -> Option<Self> {
        let trimmed = token.trim();
        if trimmed.eq_ignore_ascii_case("gzip") || trimmed.eq_ignore_ascii_case("x-gzip") {
            Some(Self::Gzip)
        } else if trimmed.eq_ignore_ascii_case("deflate") {
            Some(Self::Deflate)
        } else if trimmed.eq_ignore_ascii_case("br") || trimmed.eq_ignore_ascii_case("brotli") {
            Some(Self::Brotli)
        } else if trimmed.eq_ignore_ascii_case("zstd") {
            Some(Self::Zstd)
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::Deflate => "deflate",
            Self::Brotli => "br",
            Self::Zstd => "zstd",
        }
    }

    #[inline(always)]
    pub fn as_header_value(&self) -> http::HeaderValue {
        const GZIP_VAL: http::HeaderValue = http::HeaderValue::from_static("gzip");
        const DEFLATE_VAL: http::HeaderValue = http::HeaderValue::from_static("deflate");
        const BR_VAL: http::HeaderValue = http::HeaderValue::from_static("br");
        const ZSTD_VAL: http::HeaderValue = http::HeaderValue::from_static("zstd");
        match self {
            Self::Gzip => GZIP_VAL,
            Self::Deflate => DEFLATE_VAL,
            Self::Brotli => BR_VAL,
            Self::Zstd => ZSTD_VAL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ClientPreference {
    algorithm: Option<CompressionAlgorithm>,
    q: f32,
}

const MAX_STACK_PREFERENCES: usize = 8;

#[inline]
fn parse_q_param<'a>(segments: impl Iterator<Item = &'a str>) -> f32 {
    let mut q: f32 = 1.0;
    for param in segments {
        if let Some(parsed) = param
            .trim()
            .strip_prefix("q=")
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            q = parsed.clamp(0.0, 1.0);
        }
    }
    q
}

#[inline]
fn parse_accept_encoding_stack(
    header_val: &str,
    out: &mut [Option<ClientPreference>; MAX_STACK_PREFERENCES],
) -> usize {
    let mut count = 0;
    for part in header_val.split(',') {
        if count >= MAX_STACK_PREFERENCES {
            break;
        }
        let mut segments = part.split(';');
        let Some(token) = segments.next().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let q = parse_q_param(segments);

        if token == "*" {
            out[count] = Some(ClientPreference { algorithm: None, q });
            count += 1;
        } else if let Some(algo) = CompressionAlgorithm::from_token(token) {
            out[count] = Some(ClientPreference {
                algorithm: Some(algo),
                q,
            });
            count += 1;
        }
    }
    count
}

#[inline]
pub fn is_identity_acceptable(header_val: &str) -> bool {
    let mut identity_q: Option<f32> = None;
    let mut wildcard_q: Option<f32> = None;

    for part in header_val.split(',') {
        let mut segments = part.split(';');
        let Some(token) = segments.next().map(str::trim) else {
            continue;
        };
        if token.eq_ignore_ascii_case("identity") {
            identity_q = Some(parse_q_param(segments));
            break;
        }
        if token == "*" {
            wildcard_q = Some(parse_q_param(segments));
        }
    }

    if let Some(q) = identity_q {
        q > 0.0
    } else if let Some(q) = wildcard_q {
        q > 0.0
    } else {
        true
    }
}

pub fn negotiate_algorithm(
    accept_encoding_header: Option<&HeaderValue>,
    server_preferences: &[CompressionAlgorithm],
) -> Option<CompressionAlgorithm> {
    let trimmed = accept_encoding_header?.to_str().ok()?.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.eq_ignore_ascii_case("gzip") {
        return server_preferences
            .iter()
            .copied()
            .find(|&a| a == CompressionAlgorithm::Gzip);
    }
    if trimmed.eq_ignore_ascii_case("zstd") {
        return server_preferences
            .iter()
            .copied()
            .find(|&a| a == CompressionAlgorithm::Zstd);
    }
    if trimmed.eq_ignore_ascii_case("br") {
        return server_preferences
            .iter()
            .copied()
            .find(|&a| a == CompressionAlgorithm::Brotli);
    }

    let mut stack_prefs = [None; MAX_STACK_PREFERENCES];
    let pref_count = parse_accept_encoding_stack(trimmed, &mut stack_prefs);
    if pref_count == 0 {
        return None;
    }

    let active_prefs = &stack_prefs[..pref_count];
    let wildcard_q = active_prefs
        .iter()
        .flatten()
        .find(|p| p.algorithm.is_none())
        .map_or(0.0, |w| w.q);

    let mut best_algo: Option<CompressionAlgorithm> = None;
    let mut best_q: f32 = 0.0;

    for &server_algo in server_preferences {
        let is_forbidden = active_prefs
            .iter()
            .flatten()
            .any(|p| p.algorithm == Some(server_algo) && p.q == 0.0);
        if is_forbidden {
            continue;
        }

        let effective_q = active_prefs
            .iter()
            .flatten()
            .find(|p| p.algorithm == Some(server_algo))
            .map_or(wildcard_q, |p| p.q);

        if effective_q > best_q {
            best_q = effective_q;
            best_algo = Some(server_algo);
        }
    }

    best_algo
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiate() {
        assert_eq!(
            CompressionAlgorithm::from_token("x-gzip"),
            Some(CompressionAlgorithm::Gzip)
        );
        assert_eq!(
            CompressionAlgorithm::from_token("brotli"),
            Some(CompressionAlgorithm::Brotli)
        );
        assert_eq!(CompressionAlgorithm::from_token("lz4"), None);

        let server = [
            CompressionAlgorithm::Zstd,
            CompressionAlgorithm::Brotli,
            CompressionAlgorithm::Gzip,
        ];
        assert_eq!(
            negotiate_algorithm(Some(&HeaderValue::from_static("gzip, br, zstd")), &server),
            Some(CompressionAlgorithm::Zstd)
        );
        assert_eq!(
            negotiate_algorithm(
                Some(&HeaderValue::from_static(
                    "zstd;q=0.8, br;q=1.0, gzip;q=0.5"
                )),
                &server
            ),
            Some(CompressionAlgorithm::Brotli)
        );
        assert_eq!(
            negotiate_algorithm(
                Some(&HeaderValue::from_static("zstd;q=0, br;q=0.9")),
                &server
            ),
            Some(CompressionAlgorithm::Brotli)
        );
    }

    #[test]
    fn identity_acceptable() {
        assert!(is_identity_acceptable("gzip, deflate"));
        assert!(is_identity_acceptable("gzip, identity;q=0.5"));
        assert!(!is_identity_acceptable("gzip, identity;q=0"));
        assert!(!is_identity_acceptable("*;q=0"));
    }
}
