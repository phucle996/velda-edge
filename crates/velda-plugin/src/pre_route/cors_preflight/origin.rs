#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginPattern {
    Any,
    Exact(String),
    Subdomain { prefix: String, suffix: String },
}

const CHAR_INVALID: u8 = 0;
const CHAR_ALPHANUMERIC: u8 = 1;
const CHAR_HYPHEN: u8 = 2;
const CHAR_DOT: u8 = 4;

static SUBDOMAIN_CHAR_LUT: [u8; 256] = {
    let mut table = [CHAR_INVALID; 256];
    let mut i = b'0';
    while i <= b'9' {
        table[i as usize] = CHAR_ALPHANUMERIC;
        i += 1;
    }
    let mut i = b'a';
    while i <= b'z' {
        table[i as usize] = CHAR_ALPHANUMERIC;
        i += 1;
    }
    let mut i = b'A';
    while i <= b'Z' {
        table[i as usize] = CHAR_ALPHANUMERIC;
        i += 1;
    }
    table[b'-' as usize] = CHAR_HYPHEN;
    table[b'.' as usize] = CHAR_DOT;
    table
};

#[inline]
fn is_valid_subdomain(subdomain: &str) -> bool {
    let bytes = subdomain.as_bytes();
    if bytes.is_empty() {
        return false;
    }

    if (SUBDOMAIN_CHAR_LUT[bytes[0] as usize] & CHAR_ALPHANUMERIC) == 0
        || (SUBDOMAIN_CHAR_LUT[bytes[bytes.len() - 1] as usize] & CHAR_ALPHANUMERIC) == 0
    {
        return false;
    }

    let mut prev_dot = false;
    let mut prev_hyphen = false;

    for &b in bytes {
        let flag = SUBDOMAIN_CHAR_LUT[b as usize];
        if flag == CHAR_INVALID {
            return false;
        }

        let is_dot = (flag & CHAR_DOT) != 0;
        let is_hyphen = (flag & CHAR_HYPHEN) != 0;

        if (is_dot && prev_dot) || (is_dot && prev_hyphen) || (is_hyphen && prev_dot) {
            return false;
        }

        prev_dot = is_dot;
        prev_hyphen = is_hyphen;
    }
    true
}

impl OriginPattern {
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        if s == "*" {
            Self::Any
        } else if let Some((prefix, suffix)) = s.split_once('*') {
            Self::Subdomain {
                prefix: prefix.to_ascii_lowercase(),
                suffix: suffix.to_ascii_lowercase(),
            }
        } else {
            Self::Exact(s.to_ascii_lowercase())
        }
    }

    #[inline]
    pub fn matches(&self, origin: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(expected) => expected == origin || expected.eq_ignore_ascii_case(origin),
            Self::Subdomain { prefix, suffix } => {
                if origin.len() <= prefix.len() + suffix.len() {
                    return false;
                }
                let (o_prefix, rest) = origin.split_at(prefix.len());
                if o_prefix != prefix && !o_prefix.eq_ignore_ascii_case(prefix) {
                    return false;
                }
                let wildcard_len = origin.len() - prefix.len() - suffix.len();
                let (wildcard_part, o_suffix) = rest.split_at(wildcard_len);
                if o_suffix != suffix && !o_suffix.eq_ignore_ascii_case(suffix) {
                    return false;
                }
                is_valid_subdomain(wildcard_part)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_origin() {
        let exact = OriginPattern::parse("https://app.velda.io");
        assert!(exact.matches("https://app.velda.io"));
        assert!(exact.matches("HTTPS://APP.VELDA.IO"));
        assert!(!exact.matches("https://api.velda.io"));
        assert!(!exact.matches("https://app.velda.io:443"));

        let any = OriginPattern::parse("*");
        assert!(any.matches("https://any-domain.com") && any.matches("null"));

        let null = OriginPattern::parse("null");
        assert!(null.matches("null") && null.matches("NULL") && !null.matches("https://a.io"));

        let sub = OriginPattern::parse("https://*.velda.io");
        for valid in [
            "https://sub.velda.io",
            "https://deep.nested.velda.io",
            "HTTPS://SUB.VELDA.IO",
            "https://my-service-01.velda.io",
        ] {
            assert!(sub.matches(valid), "expected match: {valid}");
        }
        for invalid in [
            "https://evil.com/.velda.io",
            "https://evil.com@sub.velda.io",
            "https://evil.com?.velda.io",
            "https://evil.com#.velda.io",
            "https://evil.com:443.velda.io",
            "https://.velda.io",
            "https://-sub.velda.io",
            "https://sub-.velda.io",
            "https://sub..velda.io",
            "https://a.-b.velda.io",
            "http://sub.velda.io",
        ] {
            assert!(!sub.matches(invalid), "expected reject: {invalid}");
        }
    }
}
