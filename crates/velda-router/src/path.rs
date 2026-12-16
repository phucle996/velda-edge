use std::borrow::Cow;
use std::collections::VecDeque;

use crate::error::RouterError;

#[inline(always)]
pub fn is_clean_path(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes[0] != b'/' {
        return false;
    }
    if memchr::memchr3(b'\0', b'\\', b'%', bytes).is_some() {
        return false;
    }
    memchr::memmem::find(bytes, b"//").is_none() && memchr::memmem::find(bytes, b"/.").is_none()
}

#[inline(always)]
pub fn normalize_path(path: &str) -> Result<Cow<'_, str>, RouterError> {
    if is_clean_path(path.as_bytes()) {
        return Ok(Cow::Borrowed(path));
    }
    normalize_path_cold(path)
}

#[cold]
#[inline(never)]
fn normalize_path_cold(path: &str) -> Result<Cow<'static, str>, RouterError> {
    let bytes = path.as_bytes();

    if memchr::memchr(b'\0', bytes).is_some() {
        return Err(RouterError::InvalidPath {
            detail: "Prohibited null byte in URI path".into(),
        });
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
            match (bytes[i + 1], bytes[i + 2]) {
                (b'2', b'e') | (b'2', b'E') => {
                    decoded.push('.');
                    i += 3;
                }
                (b'2', b'f') | (b'2', b'F') | (b'5', b'c') | (b'5', b'C') => {
                    decoded.push('/');
                    i += 3;
                }
                _ => {
                    decoded.push(b as char);
                    i += 1;
                }
            }
        } else {
            decoded.push(b as char);
            i += 1;
        }
    }

    let mut segments: Vec<&str> = Vec::with_capacity(16);
    for part in decoded.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if segments.pop().is_none() {
                return Err(RouterError::InvalidPath {
                    detail: "Path traversal escaping URI root".into(),
                });
            }
        } else {
            segments.push(part);
        }
    }

    let mut out = String::with_capacity(path.len() + 1);
    out.push('/');
    for (idx, seg) in segments.iter().enumerate() {
        if idx > 0 {
            out.push('/');
        }
        out.push_str(seg);
    }
    if path.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }

    Ok(Cow::Owned(out))
}

#[inline]
pub fn common_prefix_len(a: &str, b: &str) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let min_len = ab.len().min(bb.len());
    let mut i = 0;

    while i + 8 <= min_len {
        let wa = u64::from_le_bytes(ab[i..i + 8].try_into().unwrap());
        let wb = u64::from_le_bytes(bb[i..i + 8].try_into().unwrap());
        let diff = wa ^ wb;
        if diff != 0 {
            return i + (diff.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }

    while i < min_len && ab[i] == bb[i] {
        i += 1;
    }
    i
}

pub(crate) static LEN_MASKS: [u64; 9] = [
    0x0000_0000_0000_0000,
    0x0000_0000_0000_00FF,
    0x0000_0000_0000_FFFF,
    0x0000_0000_00FF_FFFF,
    0x0000_0000_FFFF_FFFF,
    0x0000_00FF_FFFF_FFFF,
    0x0000_FFFF_FFFF_FFFF,
    0x00FF_FFFF_FFFF_FFFF,
    0xFFFF_FFFF_FFFF_FFFF,
];

#[inline(always)]
pub(crate) fn read_chunk_u64(bytes: &[u8]) -> u64 {
    if bytes.len() >= 8 {
        // SAFETY: `bytes.len() >= 8`, so reading 8 unaligned bytes from `bytes.as_ptr()` is in-bounds.
        let raw = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const u64) };
        u64::from_le(raw)
    } else {
        let mut buf = [0u8; 8];
        buf[..bytes.len()].copy_from_slice(bytes);
        u64::from_le_bytes(buf)
    }
}

#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntegerBlockNode {
    pub chunk: u64,
    pub children_start: u16,
    pub pattern_idx: u16,
    pub len: u8,
    pub children_count: u8,
    pub is_prefix: u8,
    pub _pad: u8,
}

const _: () = assert!(std::mem::size_of::<IntegerBlockNode>() == 16);
const _: () = assert!(std::mem::align_of::<IntegerBlockNode>() == 16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MatchedPattern {
    pub pattern_idx: u16,
    pub is_exact: bool,
}

#[derive(Debug, Clone, Default)]
struct PrefixBuilderNode {
    prefix: String,
    pattern_idx: Option<usize>,
    is_prefix: bool,
    children: Vec<PrefixBuilderNode>,
}

impl PrefixBuilderNode {
    fn insert(&mut self, path: &str, pattern_idx: usize, is_prefix: bool) {
        if path.is_empty() {
            self.pattern_idx = Some(pattern_idx);
            self.is_prefix = self.is_prefix || is_prefix;
            return;
        }

        let target_byte = path.as_bytes()[0];
        let Some(child_idx) = self
            .children
            .iter()
            .position(|c| c.prefix.as_bytes().first().copied() == Some(target_byte))
        else {
            self.children.push(PrefixBuilderNode {
                prefix: path.to_string(),
                pattern_idx: Some(pattern_idx),
                is_prefix,
                children: Vec::new(),
            });
            return;
        };

        let child = &mut self.children[child_idx];
        let common_len = common_prefix_len(&child.prefix, path);

        if common_len == child.prefix.len() {
            child.insert(&path[common_len..], pattern_idx, is_prefix);
            return;
        }

        let common_prefix = child.prefix[..common_len].to_string();
        let child_suffix = child.prefix[common_len..].to_string();
        let path_suffix = path[common_len..].to_string();

        let split_node = PrefixBuilderNode {
            prefix: common_prefix,
            pattern_idx: if path_suffix.is_empty() {
                Some(pattern_idx)
            } else {
                None
            },
            is_prefix: path_suffix.is_empty() && is_prefix,
            children: Vec::new(),
        };

        child.prefix = child_suffix;
        let old_child = std::mem::replace(child, split_node);
        self.children[child_idx].children.push(old_child);

        if !path_suffix.is_empty() {
            self.children[child_idx].children.push(PrefixBuilderNode {
                prefix: path_suffix,
                pattern_idx: Some(pattern_idx),
                is_prefix,
                children: Vec::new(),
            });
        }
    }

    fn normalize_chunk_lengths(&mut self) {
        for child in &mut self.children {
            child.normalize_chunk_lengths();
        }

        while self.prefix.len() > 8 {
            let tail_prefix = self.prefix[8..].to_string();
            self.prefix.truncate(8);

            let old_children = std::mem::take(&mut self.children);
            let old_pattern_idx = self.pattern_idx.take();
            let old_is_prefix = std::mem::replace(&mut self.is_prefix, false);

            let mut intermediate_child = PrefixBuilderNode {
                prefix: tail_prefix,
                pattern_idx: old_pattern_idx,
                is_prefix: old_is_prefix,
                children: old_children,
            };

            intermediate_child.normalize_chunk_lengths();
            self.children.push(intermediate_child);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PathPrefixMatcher {
    builder: Option<PrefixBuilderNode>,
    nodes: Vec<IntegerBlockNode>,
}

impl PathPrefixMatcher {
    pub fn new() -> Self {
        Self {
            builder: Some(PrefixBuilderNode::default()),
            nodes: Vec::new(),
        }
    }

    pub fn insert_pattern(&mut self, path: &str, pattern_idx: usize, is_prefix: bool) {
        if let Some(ref mut builder) = self.builder {
            builder.insert(path, pattern_idx, is_prefix);
        } else {
            let mut b = PrefixBuilderNode::default();
            b.insert(path, pattern_idx, is_prefix);
            self.builder = Some(b);
        }
    }

    pub fn insert(&mut self, path: &str, pattern_idx: usize) {
        self.insert_pattern(path, pattern_idx, true);
    }

    pub fn compile(&mut self) {
        let Some(mut builder) = self.builder.take() else {
            return;
        };

        builder.normalize_chunk_lengths();

        let mut nodes = Vec::new();
        let mut queue = VecDeque::new();

        nodes.push(IntegerBlockNode {
            chunk: 0,
            children_start: 0,
            pattern_idx: builder.pattern_idx.map_or(0xFFFF, |idx| idx as u16),
            len: 0,
            children_count: 0,
            is_prefix: u8::from(builder.is_prefix),
            _pad: 0,
        });
        queue.push_back((builder, 0usize));

        while let Some((parent_b, parent_idx)) = queue.pop_front() {
            if parent_b.children.is_empty() {
                continue;
            }

            let start = nodes.len();
            let count = parent_b.children.len();

            nodes[parent_idx].children_start = start as u16;
            nodes[parent_idx].children_count = count as u8;

            for child_b in &parent_b.children {
                let mut buf = [0u8; 8];
                let b = child_b.prefix.as_bytes();
                let copy_len = b.len().min(8);
                buf[..copy_len].copy_from_slice(&b[..copy_len]);

                nodes.push(IntegerBlockNode {
                    chunk: u64::from_le_bytes(buf),
                    children_start: 0,
                    pattern_idx: child_b.pattern_idx.map_or(0xFFFF, |idx| idx as u16),
                    len: copy_len as u8,
                    children_count: 0,
                    is_prefix: u8::from(child_b.is_prefix),
                    _pad: 0,
                });
            }

            for (i, child_b) in parent_b.children.into_iter().enumerate() {
                queue.push_back((child_b, start + i));
            }
        }

        self.nodes = nodes;
    }

    #[inline]
    pub fn match_path(&self, path: &str, buf: &mut [MatchedPattern; 32]) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        let mut count = 0;
        let mut current_idx = 0;
        let mut remaining = path.as_bytes();

        if self.nodes[0].pattern_idx != 0xFFFF {
            buf[count] = MatchedPattern {
                pattern_idx: self.nodes[0].pattern_idx,
                is_exact: remaining.is_empty(),
            };
            count += 1;
        }

        while !remaining.is_empty() {
            let node = &self.nodes[current_idx];
            let start = node.children_start as usize;
            let c_count = node.children_count as usize;
            if c_count == 0 {
                break;
            }

            let chunk = read_chunk_u64(remaining);
            let rem_len = remaining.len();
            let mut matched_child = None;

            for child_idx in start..start + c_count {
                let child = &self.nodes[child_idx];
                let clen = child.len as usize;
                if rem_len >= clen && ((chunk ^ child.chunk) & LEN_MASKS[clen]) == 0 {
                    matched_child = Some(child_idx);
                    break;
                }
            }

            let Some(child_idx) = matched_child else {
                break;
            };

            let child = &self.nodes[child_idx];
            remaining = &remaining[child.len as usize..];
            current_idx = child_idx;

            if child.pattern_idx != 0xFFFF && count < buf.len() {
                let is_exact = remaining.is_empty();
                let matched_prefix = &path.as_bytes()[..path.len() - remaining.len()];
                let is_boundary =
                    is_exact || remaining.starts_with(b"/") || matched_prefix.ends_with(b"/");
                if is_exact || (child.is_prefix != 0 && is_boundary) {
                    buf[count] = MatchedPattern {
                        pattern_idx: child.pattern_idx,
                        is_exact,
                    };
                    count += 1;
                }
            }
        }

        count
    }

    #[inline]
    pub fn match_prefixes(&self, path: &str, buf: &mut [usize; 32]) -> usize {
        let mut p_buf = [MatchedPattern::default(); 32];
        let count = self.match_path(path, &mut p_buf);
        for i in 0..count {
            buf[i] = p_buf[i].pattern_idx as usize;
        }
        count
    }

    #[inline(always)]
    pub fn nodes(&self) -> &[IntegerBlockNode] {
        &self.nodes
    }
}

#[inline(always)]
pub(crate) fn prefetch_l1_keep(ptr: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: Hardware prefetch is a non-faulting hint; `ptr` points into a live arena allocation.
    unsafe {
        use core::arch::x86_64::*;
        _mm_prefetch(ptr as *const i8, _MM_HINT_T0);
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: `prfm pldl1keep` is a non-faulting cache hint that neither modifies memory nor stack.
    unsafe {
        core::arch::asm!("prfm pldl1keep, [{}]", in(reg) ptr, options(nostack, readonly));
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = ptr;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_path_check() {
        for p in [
            b"/api/v1/users".as_slice(),
            b"/healthz",
            b"/",
            b"/assets/style.css",
        ] {
            assert!(is_clean_path(p));
        }
        for p in [
            b"/api//v1/users".as_slice(),
            b"/api/v1/../users",
            b"/api/v1/./users",
            b"/api/%2e%2e/users",
            b"/api\\users",
            b"/api/users\0admin",
            b"relative/path",
        ] {
            assert!(!is_clean_path(p));
        }
    }

    #[test]
    fn normalize_path_cases() {
        let borrowed = normalize_path("/api/v1/users").unwrap();
        assert!(matches!(borrowed, Cow::Borrowed(_)));
        assert_eq!(borrowed.as_ref(), "/api/v1/users");

        assert_eq!(normalize_path("/api//v1///users").unwrap(), "/api/v1/users");
        assert_eq!(normalize_path("//").unwrap(), "/");
        assert_eq!(normalize_path("/api/v1/./users").unwrap(), "/api/v1/users");
        assert_eq!(
            normalize_path("/api/v1/../v2/users").unwrap(),
            "/api/v2/users"
        );
        assert_eq!(normalize_path("/api/v1/../").unwrap(), "/api/");
        assert_eq!(normalize_path("/api/%2e%2e/v2").unwrap(), "/v2");
        assert_eq!(normalize_path("/api%2fv1/users").unwrap(), "/api/v1/users");

        assert!(normalize_path("/..").is_err());
        assert!(normalize_path("/api/../../secret").is_err());
        assert!(normalize_path("/%2e%2e/etc/passwd").is_err());
        assert!(normalize_path("/api/users\0admin").is_err());
    }

    #[test]
    fn common_prefix_len_cases() {
        let cases = [
            ("", "", 0),
            ("/api/v1/users", "/api/v1/orders", 8),
            (
                "/api/v1/clusters/us-east/tenants",
                "/api/v1/clusters/us-east/tenants",
                32,
            ),
            (
                "/api/v1/clusters/us-east/tenants/a",
                "/api/v1/clusters/us-east/tenants/b",
                33,
            ),
            ("/short", "/shorter", 6),
            ("/a", "/b", 1),
            ("abcdefg", "abcdefh", 6),
            ("0123456789abcdef", "0123456789abcdeg", 15),
        ];

        for (a, b, expected) in cases {
            assert_eq!(common_prefix_len(a, b), expected);
        }
    }

    #[test]
    fn prefix_matcher() {
        let mut matcher = PathPrefixMatcher::new();
        matcher.insert("/api/v1", 1);
        matcher.insert("/api/v2", 2);
        matcher.insert("/api", 3);
        matcher.insert("/api/v1/users", 4);
        matcher.compile();

        let mut buf = [0usize; 32];
        let count = matcher.match_prefixes("/api/v1/users/42", &mut buf);
        assert_eq!(&buf[..count], &[3, 1, 4]);
        let count = matcher.match_prefixes("/api/v2/items", &mut buf);
        assert_eq!(&buf[..count], &[3, 2]);
        let count = matcher.match_prefixes("/api/v3/orders", &mut buf);
        assert_eq!(&buf[..count], &[3]);
        assert_eq!(matcher.match_prefixes("/unknown/path", &mut buf), 0);

        let mut exact_matcher = PathPrefixMatcher::new();
        exact_matcher.insert_pattern("/api/v1/users", 10, false);
        exact_matcher.insert_pattern("/api/v1", 20, true);
        exact_matcher.insert_pattern("/healthz", 30, false);
        exact_matcher.compile();

        let mut mbuf = [MatchedPattern::default(); 32];
        assert_eq!(exact_matcher.match_path("/healthz", &mut mbuf), 1);
        assert_eq!(
            mbuf[0],
            MatchedPattern {
                pattern_idx: 30,
                is_exact: true
            }
        );
        assert_eq!(exact_matcher.match_path("/healthz/deep", &mut mbuf), 0);
        assert_eq!(exact_matcher.match_path("/api/v1/users", &mut mbuf), 2);
        assert_eq!(
            mbuf[0],
            MatchedPattern {
                pattern_idx: 20,
                is_exact: false
            }
        );
        assert_eq!(
            mbuf[1],
            MatchedPattern {
                pattern_idx: 10,
                is_exact: true
            }
        );
        assert_eq!(exact_matcher.match_path("/api/v1/users/42", &mut mbuf), 1);
        assert_eq!(
            mbuf[0],
            MatchedPattern {
                pattern_idx: 20,
                is_exact: false
            }
        );
    }
}
