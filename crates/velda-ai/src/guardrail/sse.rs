use memchr::memchr;

use super::{AiGuardrailEngine, GuardrailViolationKind, scan_json_string_bounds, skip_ws};

pub const GUARDRAIL_SSE_TERMINATE_EVENT: &[u8] = b"data: {\"error\":{\"message\":\"response terminated by AI guardrail policy\",\"type\":\"guardrail_error\",\"code\":\"guardrail_output_blocked\"}}\n\ndata: [DONE]\n\n";

const SSE_WINDOW_CAP: usize = 4096;
const SSE_WINDOW_OVERLAP: usize = 256;
const SSE_LINE_CAP: usize = 16 * 1024;

pub struct SseGuardrailScanner {
    line_buf: Vec<u8>,
    window: Vec<u8>,
    overflowed: bool,
    pub triggered: Option<GuardrailViolationKind>,
}

impl Default for SseGuardrailScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl SseGuardrailScanner {
    #[inline]
    pub fn new() -> Self {
        Self {
            line_buf: Vec::with_capacity(512),
            window: Vec::with_capacity(SSE_WINDOW_CAP),
            overflowed: false,
            triggered: None,
        }
    }

    pub fn feed(
        &mut self,
        chunk: &[u8],
        engine: &AiGuardrailEngine,
    ) -> Option<GuardrailViolationKind> {
        if !engine.scans_output() {
            return None;
        }
        if let Some(v) = self.triggered {
            return Some(v);
        }

        let mut start = 0usize;
        let mut i = 0usize;
        while i < chunk.len() {
            if chunk[i] == b'\n' {
                let seg = &chunk[start..i];
                if self.line_buf.is_empty() && !self.overflowed {
                    if let Some(v) = self.inspect_sse_line(seg, engine) {
                        self.triggered = Some(v);
                        return Some(v);
                    }
                } else {
                    if !self.overflowed && self.line_buf.len() + seg.len() <= SSE_LINE_CAP {
                        self.line_buf.extend_from_slice(seg);
                        let line = std::mem::take(&mut self.line_buf);
                        let hit = self.inspect_sse_line(&line, engine);
                        self.line_buf = line;
                        if let Some(v) = hit {
                            self.line_buf.clear();
                            self.overflowed = false;
                            self.triggered = Some(v);
                            return Some(v);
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
        None
    }

    fn inspect_sse_line(
        &mut self,
        line: &[u8],
        engine: &AiGuardrailEngine,
    ) -> Option<GuardrailViolationKind> {
        let mut s = line;
        if let Some(stripped) = s.strip_suffix(b"\r") {
            s = stripped;
        }
        s = s.strip_prefix(b"data:")?;
        while let Some(&b) = s.first() {
            if b == b' ' || b == b'\t' {
                s = &s[1..];
            } else {
                break;
            }
        }
        if s.is_empty() || s == b"[DONE]" {
            return None;
        }

        // Extract delta `"content"` / `"text"` / `"delta"` string literals and append into
        // sliding window so multi-token secrets are concatenated before DFA + PII scan.
        let before_len = self.window.len();
        extract_delta_text_into(s, &mut self.window);
        if self.window.len() == before_len {
            return None;
        }

        if let Some(v) = engine.find_first_violation(&self.window) {
            return Some(v);
        }

        if self.window.len() >= SSE_WINDOW_CAP {
            let keep_from = self.window.len().saturating_sub(SSE_WINDOW_OVERLAP);
            self.window.drain(..keep_from);
        }
        None
    }
}

fn extract_delta_text_into(json_line: &[u8], dst: &mut Vec<u8>) {
    let mut i = 0usize;
    while i < json_line.len() {
        let Some(rel) = memchr(b'"', &json_line[i..]) else {
            break;
        };
        let open_q = i + rel;
        let Some((k_start, k_end)) = scan_json_string_bounds(json_line, open_q) else {
            break;
        };
        i = k_end + 1;
        let colon = skip_ws(json_line, i);
        if colon >= json_line.len() || json_line[colon] != b':' {
            continue;
        }
        let key = &json_line[k_start..k_end];
        if key != b"content" && key != b"text" && key != b"reasoning_content" {
            continue;
        }
        let v_pos = skip_ws(json_line, colon + 1);
        if v_pos < json_line.len()
            && json_line[v_pos] == b'"'
            && let Some((v_start, v_end)) = scan_json_string_bounds(json_line, v_pos)
        {
            dst.extend_from_slice(&json_line[v_start..v_end]);
            i = v_end + 1;
        }
    }
}
