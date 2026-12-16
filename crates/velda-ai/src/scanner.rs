use crate::error::OpenAiErrorKind;

const PREFIX_HASH_LIMIT: usize = 1024;
const SSE_LINE_CAP: usize = 16 * 1024;
pub const MAX_TOKENS_PER_REQ: u64 = 67_108_864;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiEndpointKind {
    ChatCompletions,
    Completions,
    Responses,
    Embeddings,
    ListModels,
}

impl AiEndpointKind {
    #[inline(always)]
    pub const fn requires_streaming(self) -> bool {
        matches!(
            self,
            Self::ChatCompletions | Self::Completions | Self::Responses
        )
    }

    #[inline(always)]
    pub const fn needs_stream_options_usage(self) -> bool {
        matches!(self, Self::ChatCompletions | Self::Completions)
    }
}

#[inline]
pub fn match_openai_path(
    method: &[u8],
    raw_path: &[u8],
) -> Result<AiEndpointKind, OpenAiErrorKind> {
    let mut end = raw_path.len();
    let mut i = 0;
    while i < raw_path.len() {
        if raw_path[i] == b'?' {
            end = i;
            break;
        }
        i += 1;
    }
    let path = &raw_path[..end];
    match path {
        b"/v1/chat/completions" => {
            if method == b"POST" {
                Ok(AiEndpointKind::ChatCompletions)
            } else {
                Err(OpenAiErrorKind::MethodNotAllowed)
            }
        }
        b"/v1/completions" => {
            if method == b"POST" {
                Ok(AiEndpointKind::Completions)
            } else {
                Err(OpenAiErrorKind::MethodNotAllowed)
            }
        }
        b"/v1/responses" => {
            if method == b"POST" {
                Ok(AiEndpointKind::Responses)
            } else {
                Err(OpenAiErrorKind::MethodNotAllowed)
            }
        }
        b"/v1/embeddings" => {
            if method == b"POST" {
                Ok(AiEndpointKind::Embeddings)
            } else {
                Err(OpenAiErrorKind::MethodNotAllowed)
            }
        }
        b"/v1/models" => {
            if method == b"GET" {
                Ok(AiEndpointKind::ListModels)
            } else {
                Err(OpenAiErrorKind::MethodNotAllowed)
            }
        }
        _ => Err(OpenAiErrorKind::EndpointNotFound),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct ScannedAiRequest<'a> {
    pub include_usage_false_span: Option<(usize, usize)>,
    pub model: &'a [u8],
    pub stream_options_open_brace: Option<usize>,
    pub root_close_brace: usize,
    pub prefix_hash: u64,
    pub stream: Option<bool>,
    pub has_include_usage: bool,
    pub stream_options_has_entries: bool,
    pub root_has_entries: bool,
}

#[inline(always)]
pub(crate) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            _ => break,
        }
    }
    i
}

#[inline]
pub(crate) fn scan_json_string(b: &[u8], open_quote: usize) -> Option<(usize, usize)> {
    debug_assert_eq!(b[open_quote], b'"');
    let mut i = open_quote + 1;
    while i < b.len() {
        let rel = memchr::memchr2(b'"', b'\\', &b[i..])?;
        let hit = i + rel;
        if b[hit] == b'"' {
            return Some((open_quote + 1, hit));
        }
        i = hit + 2;
    }
    None
}

#[inline(never)]
fn skip_json_value(b: &[u8], start: usize) -> Option<usize> {
    let i = skip_ws(b, start);
    if i >= b.len() {
        return None;
    }
    match b[i] {
        b'"' => scan_json_string(b, i).map(|(_, end)| end + 1),
        b'{' | b'[' => {
            let mut depth: u32 = 1;
            let mut pos = i + 1;
            while pos < b.len() && depth > 0 {
                match b[pos] {
                    b'"' => {
                        let (_, end) = scan_json_string(b, pos)?;
                        pos = end + 1;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        pos += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        pos += 1;
                    }
                    _ => pos += 1,
                }
            }
            if depth == 0 { Some(pos) } else { None }
        }
        _ => {
            let mut pos = i;
            while pos < b.len() {
                match b[pos] {
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' => break,
                    _ => pos += 1,
                }
            }
            if pos > i { Some(pos) } else { None }
        }
    }
}

#[inline(always)]
fn fnv1a_update(mut h: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    h
}

pub fn scan_openai_request(body: &[u8]) -> Result<ScannedAiRequest<'_>, OpenAiErrorKind> {
    let mut i = skip_ws(body, 0);
    if i >= body.len() || body[i] != b'{' {
        return Err(OpenAiErrorKind::InvalidJson);
    }
    i = skip_ws(body, i + 1);

    let mut model: &[u8] = &[];
    let mut saw_model = false;
    let mut stream: Option<bool> = None;
    let mut saw_stream = false;
    let mut saw_stream_options = false;
    let mut has_include_usage = false;
    let mut stream_options_open_brace: Option<usize> = None;
    let mut stream_options_has_entries = false;
    let mut include_usage_false_span: Option<(usize, usize)> = None;
    let mut prefix_slice: &[u8] = &[];

    if i < body.len() && body[i] == b'}' {
        if skip_ws(body, i + 1) != body.len() {
            return Err(OpenAiErrorKind::InvalidJson);
        }
        return Ok(ScannedAiRequest {
            model,
            stream,
            has_include_usage,
            stream_options_open_brace,
            stream_options_has_entries,
            include_usage_false_span,
            root_close_brace: i,
            root_has_entries: false,
            prefix_hash: 0xcbf2_9ce4_8422_2325,
        });
    }

    loop {
        if i >= body.len() || body[i] != b'"' {
            return Err(OpenAiErrorKind::InvalidJson);
        }
        let (ks, ke) = scan_json_string(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
        let key = body.get(ks..ke).ok_or(OpenAiErrorKind::InvalidJson)?;
        if memchr::memchr(b'\\', key).is_some() {
            return Err(OpenAiErrorKind::InvalidJson);
        }

        i = skip_ws(body, ke + 1);
        if body.get(i) != Some(&b':') {
            return Err(OpenAiErrorKind::InvalidJson);
        }
        i = skip_ws(body, i + 1);
        let Some(&val_byte) = body.get(i) else {
            return Err(OpenAiErrorKind::InvalidJson);
        };

        let val_start = i;
        match key {
            b"model" => {
                if saw_model {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                saw_model = true;
                if val_byte == b'"' {
                    let (vs, ve) = scan_json_string(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
                    let val = body.get(vs..ve).ok_or(OpenAiErrorKind::InvalidJson)?;
                    if memchr::memchr(b'\\', val).is_some() {
                        return Err(OpenAiErrorKind::InvalidJson);
                    }
                    model = val;
                    i = ve + 1;
                } else {
                    i = skip_json_value(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
                }
            }
            b"stream" => {
                if saw_stream {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                saw_stream = true;
                let tail = body.get(i..).unwrap_or(&[]);
                if tail.starts_with(b"true") {
                    stream = Some(true);
                    i += 4;
                } else if tail.starts_with(b"false") {
                    stream = Some(false);
                    i += 5;
                } else {
                    stream = None;
                    i = skip_json_value(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
                }
            }
            b"stream_options" if val_byte == b'{' => {
                if saw_stream_options {
                    return Err(OpenAiErrorKind::InvalidJson);
                }
                saw_stream_options = true;
                stream_options_open_brace = Some(i);
                let mut saw_include_usage = false;
                let mut j = skip_ws(body, i + 1);
                if body.get(j) == Some(&b'}') {
                    i = j + 1;
                } else {
                    loop {
                        if body.get(j) != Some(&b'"') {
                            return Err(OpenAiErrorKind::InvalidJson);
                        }
                        let (sks, ske) =
                            scan_json_string(body, j).ok_or(OpenAiErrorKind::InvalidJson)?;
                        let skey = body.get(sks..ske).ok_or(OpenAiErrorKind::InvalidJson)?;
                        if memchr::memchr(b'\\', skey).is_some() {
                            return Err(OpenAiErrorKind::InvalidJson);
                        }
                        stream_options_has_entries = true;
                        j = skip_ws(body, ske + 1);
                        if body.get(j) != Some(&b':') {
                            return Err(OpenAiErrorKind::InvalidJson);
                        }
                        j = skip_ws(body, j + 1);
                        if j >= body.len() {
                            return Err(OpenAiErrorKind::InvalidJson);
                        }
                        if skey == b"include_usage" {
                            if saw_include_usage {
                                return Err(OpenAiErrorKind::InvalidJson);
                            }
                            saw_include_usage = true;
                            let sub_tail = body.get(j..).unwrap_or(&[]);
                            if sub_tail.starts_with(b"true") {
                                has_include_usage = true;
                                include_usage_false_span = None;
                                j += 4;
                            } else if sub_tail.starts_with(b"false") {
                                has_include_usage = false;
                                include_usage_false_span = Some((j, j + 5));
                                j += 5;
                            } else {
                                j = skip_json_value(body, j).ok_or(OpenAiErrorKind::InvalidJson)?;
                            }
                        } else {
                            j = skip_json_value(body, j).ok_or(OpenAiErrorKind::InvalidJson)?;
                        }
                        j = skip_ws(body, j);
                        match body.get(j) {
                            Some(&b',') => {
                                j = skip_ws(body, j + 1);
                                continue;
                            }
                            Some(&b'}') => {
                                i = j + 1;
                                break;
                            }
                            _ => return Err(OpenAiErrorKind::InvalidJson),
                        }
                    }
                }
            }
            b"messages" | b"input" | b"prompt" => {
                let end = skip_json_value(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
                if prefix_slice.is_empty() {
                    let (p_start, p_end) = if val_byte == b'[' {
                        let elem_start = skip_ws(body, val_start + 1);
                        if elem_start < end && body.get(elem_start) != Some(&b']') {
                            let elem_end = skip_json_value(body, elem_start).unwrap_or(end);
                            (elem_start, elem_end.min(elem_start + PREFIX_HASH_LIMIT))
                        } else {
                            (val_start, end.min(val_start + PREFIX_HASH_LIMIT))
                        }
                    } else {
                        (val_start, end.min(val_start + 256))
                    };
                    prefix_slice = body.get(p_start..p_end).unwrap_or(&[]);
                }
                i = end;
            }
            _ => {
                i = skip_json_value(body, i).ok_or(OpenAiErrorKind::InvalidJson)?;
            }
        }

        i = skip_ws(body, i);
        if i >= body.len() {
            return Err(OpenAiErrorKind::InvalidJson);
        }
        if body[i] == b',' {
            i = skip_ws(body, i + 1);
            continue;
        }
        if body[i] == b'}' {
            if skip_ws(body, i + 1) != body.len() {
                return Err(OpenAiErrorKind::InvalidJson);
            }
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            h = fnv1a_update(h, model);
            h = fnv1a_update(h, b"\x00");
            h = fnv1a_update(h, prefix_slice);
            return Ok(ScannedAiRequest {
                model,
                stream,
                has_include_usage,
                stream_options_open_brace,
                stream_options_has_entries,
                include_usage_false_span,
                root_close_brace: i,
                root_has_entries: true,
                prefix_hash: h,
            });
        }
        return Err(OpenAiErrorKind::InvalidJson);
    }
}

pub fn ensure_include_usage(body: &[u8], scan: &ScannedAiRequest<'_>, out: &mut Vec<u8>) -> bool {
    if scan.has_include_usage {
        return false;
    }
    out.clear();
    if let Some((f_start, f_end)) = scan.include_usage_false_span {
        out.reserve(body.len());
        out.extend_from_slice(&body[..f_start]);
        out.extend_from_slice(b"true");
        out.extend_from_slice(&body[f_end..]);
        return true;
    }
    if let Some(open) = scan.stream_options_open_brace {
        let insert = if scan.stream_options_has_entries {
            b"\"include_usage\":true," as &[u8]
        } else {
            b"\"include_usage\":true" as &[u8]
        };
        out.reserve(body.len() + insert.len());
        out.extend_from_slice(&body[..open + 1]);
        out.extend_from_slice(insert);
        out.extend_from_slice(&body[open + 1..]);
        return true;
    }
    let insert = if scan.root_has_entries {
        b",\"stream_options\":{\"include_usage\":true}" as &[u8]
    } else {
        b"\"stream_options\":{\"include_usage\":true}" as &[u8]
    };
    out.reserve(body.len() + insert.len());
    out.extend_from_slice(&body[..scan.root_close_brace]);
    out.extend_from_slice(insert);
    out.extend_from_slice(&body[scan.root_close_brace..]);
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

#[inline]
fn parse_u64_ascii(b: &[u8], start: usize) -> Option<(u64, usize)> {
    let mut i = start;
    if i >= b.len() || !b[i].is_ascii_digit() {
        return None;
    }
    let mut acc = 0u64;
    while i < b.len() && b[i].is_ascii_digit() {
        acc = acc.saturating_mul(10).saturating_add((b[i] - b'0') as u64);
        i += 1;
    }
    Some((acc, i))
}

#[inline]
fn find_usage_key(haystack: &[u8], from: usize) -> Option<usize> {
    let len = haystack.len();
    if len < 7 + from {
        return None;
    }
    let limit = len - 7;
    let mut i = from;

    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        use std::arch::x86_64::{
            _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
        };
        // SAFETY: target_feature = "avx2" is enabled at compile time; loop condition guarantees i + 32 <= len.
        unsafe {
            let q = _mm256_set1_epi8(b'"' as i8);
            while i + 32 <= len {
                let chunk = _mm256_loadu_si256(haystack.as_ptr().add(i).cast());
                let mut mask = _mm256_movemask_epi8(_mm256_cmpeq_epi8(chunk, q)) as u32;
                while mask != 0 {
                    let bit = mask.trailing_zeros() as usize;
                    let idx = i + bit;
                    if idx <= limit && is_unescaped_usage_key(haystack, idx) {
                        return Some(idx);
                    }
                    mask &= mask - 1;
                }
                i += 32;
            }
        }
    }

    while i <= limit {
        if haystack[i] == b'"' && is_unescaped_usage_key(haystack, i) {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[inline(always)]
fn is_unescaped_usage_key(haystack: &[u8], idx: usize) -> bool {
    if &haystack[idx..idx + 7] != b"\"usage\"" {
        return false;
    }
    if idx > 0 && haystack[idx - 1] == b'\\' {
        return false;
    }
    let mut p = idx;
    while p > 0 {
        p -= 1;
        match haystack[p] {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'{' | b',' => return true,
            _ => return false,
        }
    }
    false
}

pub fn scan_usage(bytes: &[u8]) -> Option<TokenUsage> {
    let mut pos = 0usize;
    let mut last_usage: Option<TokenUsage> = None;

    while let Some(found) = find_usage_key(bytes, pos) {
        let mut i = skip_ws(bytes, found + 7);
        pos = found + 7;
        if i >= bytes.len() || bytes[i] != b':' {
            continue;
        }
        i = skip_ws(bytes, i + 1);
        if i >= bytes.len() || bytes[i] != b'{' {
            continue;
        }
        i = skip_ws(bytes, i + 1);

        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut total_tokens = 0u64;
        let mut saw_any = false;

        while i < bytes.len() && bytes[i] != b'}' {
            if bytes[i] != b'"' {
                break;
            }
            let Some((ks, ke)) = scan_json_string(bytes, i) else {
                break;
            };
            let key = &bytes[ks..ke];
            i = skip_ws(bytes, ke + 1);
            if i >= bytes.len() || bytes[i] != b':' {
                break;
            }
            i = skip_ws(bytes, i + 1);
            if i >= bytes.len() {
                break;
            }
            let parsed = match key {
                b"prompt_tokens" | b"input_tokens" => parse_u64_ascii(bytes, i).map(|(v, next)| {
                    input_tokens = v.min(MAX_TOKENS_PER_REQ);
                    saw_any = true;
                    next
                }),
                b"completion_tokens" | b"output_tokens" => {
                    parse_u64_ascii(bytes, i).map(|(v, next)| {
                        output_tokens = v.min(MAX_TOKENS_PER_REQ);
                        saw_any = true;
                        next
                    })
                }
                b"total_tokens" => parse_u64_ascii(bytes, i).map(|(v, next)| {
                    total_tokens = v.min(MAX_TOKENS_PER_REQ);
                    saw_any = true;
                    next
                }),
                _ => None,
            };
            if let Some(next) = parsed {
                i = next;
            } else {
                let Some(next) = skip_json_value(bytes, i) else {
                    break;
                };
                i = next;
            }
            i = skip_ws(bytes, i);
            if i < bytes.len() && bytes[i] == b',' {
                i = skip_ws(bytes, i + 1);
            }
        }

        if saw_any {
            let total = if total_tokens > 0 {
                total_tokens
            } else {
                input_tokens
                    .saturating_add(output_tokens)
                    .min(MAX_TOKENS_PER_REQ)
            };
            last_usage = Some(TokenUsage {
                input_tokens,
                output_tokens,
                total_tokens: total,
            });
        }
        pos = i.max(pos);
    }

    last_usage
}

#[derive(Default)]
#[repr(C)]
pub struct SseUsageScanner {
    pub usage: Option<TokenUsage>,
    line_buf: Vec<u8>,
    overflowed: bool,
}

const _: () = {
    assert!(std::mem::size_of::<TokenUsage>() == 24);
    assert!(std::mem::size_of::<ScannedAiRequest<'static>>() == 80);
    assert!(std::mem::size_of::<SseUsageScanner>() == 64);
};

impl SseUsageScanner {
    #[inline]
    pub fn new() -> Self {
        Self {
            line_buf: Vec::with_capacity(512),
            overflowed: false,
            usage: None,
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        let mut start = 0usize;
        let mut i = 0usize;
        while i < chunk.len() {
            if chunk[i] == b'\n' {
                let seg = &chunk[start..i];
                if self.line_buf.is_empty() && !self.overflowed {
                    if let Some(u) = scan_usage(seg) {
                        self.usage = Some(u);
                    }
                } else {
                    if !self.overflowed && self.line_buf.len() + seg.len() <= SSE_LINE_CAP {
                        self.line_buf.extend_from_slice(seg);
                        if let Some(u) = scan_usage(&self.line_buf) {
                            self.usage = Some(u);
                        }
                    }
                    self.line_buf.clear();
                    self.overflowed = false;
                }
                start = i + 1;
            }
            i += 1;
        }
        let tail = &chunk[start..];
        if !tail.is_empty() && !self.overflowed {
            if self.line_buf.len() + tail.len() <= SSE_LINE_CAP {
                self.line_buf.extend_from_slice(tail);
            } else {
                self.line_buf.clear();
                self.overflowed = true;
            }
        }
    }

    #[inline]
    pub fn finish(&mut self) -> Option<TokenUsage> {
        if !self.line_buf.is_empty()
            && !self.overflowed
            && let Some(u) = scan_usage(&self.line_buf)
        {
            self.usage = Some(u);
        }
        self.line_buf.clear();
        self.overflowed = false;
        self.usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::OpenAiErrorKind;

    #[test]
    fn scan_request_and_inject_usage() {
        assert_eq!(
            match_openai_path(b"POST", b"/v1/chat/completions?foo=1"),
            Ok(AiEndpointKind::ChatCompletions)
        );
        assert_eq!(
            match_openai_path(b"GET", b"/v1/chat/completions"),
            Err(OpenAiErrorKind::MethodNotAllowed)
        );
        assert_eq!(
            match_openai_path(b"GET", b"/v1/models"),
            Ok(AiEndpointKind::ListModels)
        );

        let body = br#"{"messages":[{"role":"user","content":"\"stream\":true,\"model\":\"spoof\""}],"model":"llama-3.3-70b","stream":false}"#;
        let scan = scan_openai_request(body).unwrap();
        assert_eq!(scan.model, b"llama-3.3-70b");
        assert_eq!(scan.stream, Some(false));
        assert!(!scan.has_include_usage);

        let body2 =
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":false}}"#;
        let scan2 = scan_openai_request(body2).unwrap();
        assert_eq!(scan2.stream, Some(true));
        assert!(!scan2.has_include_usage);
        let mut out = Vec::new();
        assert!(ensure_include_usage(body2, &scan2, &mut out));
        assert_eq!(
            out,
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":true}}"#
        );

        let body3 = br#"{"model":"qwen-72b","stream":true}"#;
        let scan3 = scan_openai_request(body3).unwrap();
        assert!(ensure_include_usage(body3, &scan3, &mut out));
        assert_eq!(
            out,
            br#"{"model":"qwen-72b","stream":true,"stream_options":{"include_usage":true}}"#
        );

        let turn1 = br#"{"model":"smollm2:135m","stream":true,"messages":[{"role":"system","content":"shared sys"},{"role":"user","content":"q1"}]}"#;
        let turn2 = br#"{"model":"smollm2:135m","stream":true,"messages":[{"role":"system","content":"shared sys"},{"role":"user","content":"different q2"}]}"#;
        assert_eq!(
            scan_openai_request(turn1).unwrap().prefix_hash,
            scan_openai_request(turn2).unwrap().prefix_hash
        );
    }

    #[test]
    fn scan_sse_usage() {
        let mut s = SseUsageScanner::new();
        s.feed(b"data: {\"id\":\"1\",\"usage\":null}\n\ndata: {\"id\":\"2\",\"usa");
        s.feed(b"ge\":{\"prompt_tokens\":120,\"prompt_tokens_details\":{\"cached_tokens\":64},\"completion_tokens\":45,\"total_tokens\":165}}\n\ndata: [DONE]\n\n");
        assert_eq!(
            s.finish(),
            Some(TokenUsage {
                input_tokens: 120,
                output_tokens: 45,
                total_tokens: 165,
            })
        );

        let resp_api = br#"{"usage":{"input_tokens":30,"output_tokens":12}}"#;
        assert_eq!(
            scan_usage(resp_api),
            Some(TokenUsage {
                input_tokens: 30,
                output_tokens: 12,
                total_tokens: 42,
            })
        );
        assert_eq!(
            scan_usage(br#"{"usage":{"input_tokens":18446744073709551615,"output_tokens":18446744073709551615}}"#),
            Some(TokenUsage {
                input_tokens: MAX_TOKENS_PER_REQ,
                output_tokens: MAX_TOKENS_PER_REQ,
                total_tokens: MAX_TOKENS_PER_REQ,
            })
        );
        assert_eq!(scan_usage(br#"{"choices":[{"text":"hi"}]}"#), None);
        assert_eq!(
            scan_usage(br#"{"choices":[{"delta":{"content":"{\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}"}}]}"#),
            None
        );
    }
}
