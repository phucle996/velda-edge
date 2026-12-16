use memchr::{memchr, memchr2};

use super::CACHE_MAX_QUERY_BYTES;

#[derive(Debug, Clone, Copy)]
pub struct ExtractedCacheQuery<'a> {
    pub namespace_hash: u128,
    pub exact_hash: u128,
    pub query_text: &'a str,
}

pub fn extract_cache_query<'a>(
    key_hash: &[u8; 32],
    model: &[u8],
    body: &'a [u8],
) -> Option<ExtractedCacheQuery<'a>> {
    let mut i = skip_ws(body, 0);
    if body.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(body, i + 1);

    let mut temp_bucket: u8 = 10;
    let mut messages_span: Option<(usize, usize)> = None;
    let mut prompt_span: Option<(usize, usize)> = None;

    while let Some(&cur_b) = body.get(i) {
        if cur_b == b'}' {
            break;
        }
        if cur_b != b'"' {
            return None;
        }
        let (k_start, k_end) = scan_json_string(body, i)?;
        let key = body.get(k_start..k_end)?;
        if memchr(b'\\', key).is_some() {
            return None;
        }
        i = skip_ws(body, k_end + 1);
        if body.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(body, i + 1);
        let &vb = body.get(i)?;

        match key {
            b"tools" | b"tool_choice" | b"functions" | b"function_call" => {
                if !body.get(i..)?.starts_with(b"null") {
                    return None;
                }
                i = skip_json_value(body, i)?;
            }
            b"temperature" => {
                let end = skip_json_value(body, i)?;
                if let Some(raw) = body.get(i..end)
                    && let Ok(s) = std::str::from_utf8(raw)
                    && let Ok(v) = s.trim().parse::<f32>()
                    && v.is_finite()
                {
                    temp_bucket = (v.clamp(0.0, 2.0) * 10.0).round() as u8;
                }
                i = end;
            }
            b"messages" => {
                if vb != b'[' {
                    return None;
                }
                let end = skip_json_value(body, i)?;
                messages_span = Some((i, end));
                i = end;
            }
            b"prompt" => {
                if vb == b'"' {
                    let (s, e) = scan_json_string(body, i)?;
                    prompt_span = Some((s, e));
                    i = e + 1;
                } else {
                    return None;
                }
            }
            _ => {
                i = skip_json_value(body, i)?;
            }
        }
        i = skip_ws(body, i);
        if body.get(i) == Some(&b',') {
            i = skip_ws(body, i + 1);
        }
    }
    if body.get(i) != Some(&b'}') {
        return None;
    }

    let mut ctx_hasher = Hash128::new();
    let query_raw: &[u8];

    if let Some((ms, me)) = messages_span {
        let mut prev: Option<(&[u8], &[u8])> = None;
        let mut p = skip_ws(body, ms + 1);
        while p < me && body.get(p) != Some(&b']') {
            if body.get(p) != Some(&b'{') {
                return None;
            }
            let obj_end = skip_json_value(body, p)?;
            let mut role: Option<&[u8]> = None;
            let mut content: Option<&[u8]> = None;
            let mut q = skip_ws(body, p + 1);
            while q < obj_end && body.get(q) != Some(&b'}') {
                if body.get(q) != Some(&b'"') {
                    return None;
                }
                let (ks, ke) = scan_json_string(body, q)?;
                let fk = body.get(ks..ke)?;
                if memchr(b'\\', fk).is_some() {
                    return None;
                }
                q = skip_ws(body, ke + 1);
                if q >= obj_end || body.get(q) != Some(&b':') {
                    return None;
                }
                q = skip_ws(body, q + 1);
                if fk == b"role" && q < obj_end && body.get(q) == Some(&b'"') {
                    let (vs, ve) = scan_json_string(body, q)?;
                    role = Some(body.get(vs..ve)?);
                    q = ve + 1;
                } else if fk == b"content" && q < obj_end && body.get(q) == Some(&b'"') {
                    let (vs, ve) = scan_json_string(body, q)?;
                    content = Some(body.get(vs..ve)?);
                    q = ve + 1;
                } else if fk == b"content" {
                    return None;
                } else {
                    q = skip_json_value(body, q)?;
                }
                q = skip_ws(body, q);
                if q < obj_end && body.get(q) == Some(&b',') {
                    q = skip_ws(body, q + 1);
                }
            }
            let cur = (role?, content?);
            if let Some((pr, pc)) = prev {
                ctx_hasher.update(pr);
                ctx_hasher.update(&[0x1f]);
                ctx_hasher.update(pc);
                ctx_hasher.update(&[0x1e]);
            }
            prev = Some(cur);
            p = skip_ws(body, obj_end);
            if p < me && body.get(p) == Some(&b',') {
                p = skip_ws(body, p + 1);
            }
        }
        let (last_role, last_content) = prev?;
        if last_role != b"user" {
            return None;
        }
        query_raw = last_content;
    } else if let Some((ps, pe)) = prompt_span {
        query_raw = body.get(ps..pe)?;
    } else {
        return None;
    }

    if query_raw.is_empty() || query_raw.len() > CACHE_MAX_QUERY_BYTES {
        return None;
    }

    let query_text = std::str::from_utf8(query_raw).ok()?.trim();
    if query_text.is_empty() {
        return None;
    }

    let mut ns_hasher = Hash128::new();
    ns_hasher.update(key_hash);
    ns_hasher.update(&[0x00, temp_bucket]);
    ns_hasher.update(model);
    ns_hasher.update(&[0x00]);
    ns_hasher.update(&ctx_hasher.finish().to_le_bytes());
    let namespace_hash = ns_hasher.finish();

    let mut exact_hasher = Hash128::new();
    exact_hasher.update(&namespace_hash.to_le_bytes());
    hash_normalized_prompt(query_text.as_bytes(), &mut exact_hasher);
    let exact_hash = exact_hasher.finish();

    Some(ExtractedCacheQuery {
        namespace_hash,
        exact_hash,
        query_text,
    })
}

fn hash_normalized_prompt(raw: &[u8], hasher: &mut Hash128) {
    let mut end = raw.len();
    while end > 0
        && matches!(
            raw[end - 1],
            b' ' | b'\t' | b'\r' | b'\n' | b'?' | b'.' | b'!' | b',' | b';' | b':'
        )
    {
        end -= 1;
    }
    let mut in_ws = true;
    for &b in &raw[..end] {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            if !in_ws {
                hasher.update(b" ");
                in_ws = true;
            }
        } else {
            let lower = b.to_ascii_lowercase();
            hasher.update(&[lower]);
            in_ws = false;
        }
    }
}

struct Hash128 {
    lo: u64,
    hi: u64,
}

impl Hash128 {
    #[inline(always)]
    const fn new() -> Self {
        Self {
            lo: 0xcbf2_9ce4_8422_2325,
            hi: 0x8422_2325_cbf2_9ce4,
        }
    }

    #[inline(always)]
    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.lo ^= b as u64;
            self.lo = self.lo.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi ^= (b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            self.hi = self.hi.rotate_left(13).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
    }

    #[inline(always)]
    const fn finish(&self) -> u128 {
        ((self.hi as u128) << 64) | (self.lo as u128)
    }
}

#[inline(always)]
pub(super) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            _ => break,
        }
    }
    i
}

#[inline]
fn scan_json_string(b: &[u8], open_quote: usize) -> Option<(usize, usize)> {
    debug_assert_eq!(b[open_quote], b'"');
    let mut i = open_quote + 1;
    while i < b.len() {
        let rel = memchr2(b'"', b'\\', &b[i..])?;
        let hit = i + rel;
        if b[hit] == b'"' {
            return Some((open_quote + 1, hit));
        }
        i = hit + 2;
    }
    None
}

fn skip_json_value(b: &[u8], start: usize) -> Option<usize> {
    let i = skip_ws(b, start);
    if i >= b.len() {
        return None;
    }
    match b[i] {
        b'"' => {
            let (_, end) = scan_json_string(b, i)?;
            Some(end + 1)
        }
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut p = i;
            while p < b.len() {
                match b[p] {
                    b'"' => {
                        let (_, end) = scan_json_string(b, p)?;
                        p = end + 1;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        p += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        p += 1;
                        if depth == 0 {
                            return Some(p);
                        }
                    }
                    _ => {
                        let rel = memchr(b'"', &b[p..]);
                        let mut q = p + 1;
                        let limit = rel.map(|r| p + r).unwrap_or(b.len());
                        while q < limit {
                            if matches!(b[q], b'{' | b'[' | b'}' | b']') {
                                break;
                            }
                            q += 1;
                        }
                        p = q;
                    }
                }
            }
            None
        }
        _ => {
            let mut p = i;
            while p < b.len() && !matches!(b[p], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
            {
                p += 1;
            }
            Some(p)
        }
    }
}
