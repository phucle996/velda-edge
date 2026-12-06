use super::plugin::HealthProbeConfig;
use super::state::HealthState;

const RESP_200: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

const RESP_503: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

const RESP_404: &[u8] = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

const LEN_200: usize = RESP_200.len();
const LEN_503: usize = RESP_503.len();
const LEN_404: usize = RESP_404.len();
const TOTAL_WIRE_LEN: usize = LEN_200 + LEN_503 + LEN_404;

#[repr(C, align(64))]
struct ContiguousWireResponses {
    raw: [u8; TOTAL_WIRE_LEN],
}

const fn make_wire_responses() -> ContiguousWireResponses {
    let mut raw = [0u8; TOTAL_WIRE_LEN];
    let mut i = 0;
    let mut j = 0;
    while j < LEN_200 {
        raw[i] = RESP_200[j];
        i += 1;
        j += 1;
    }
    j = 0;
    while j < LEN_503 {
        raw[i] = RESP_503[j];
        i += 1;
        j += 1;
    }
    j = 0;
    while j < LEN_404 {
        raw[i] = RESP_404[j];
        i += 1;
        j += 1;
    }
    ContiguousWireResponses { raw }
}

static WIRE_RESPONSES: ContiguousWireResponses = make_wire_responses();

const OFFSETS: [u8; 3] = [0, 57, 131];
const LENGTHS: [u8; 3] = [57, 74, 64];

#[inline(always)]
fn get_wire_response(index: usize) -> &'static [u8] {
    let idx = index.min(2);
    let start = OFFSETS[idx] as usize;
    let end = start + LENGTHS[idx] as usize;
    &WIRE_RESPONSES.raw[start..end]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SwarToken {
    val_u64: u64,
    mask_u64: u64,
    trail_offset: u8,
    trail_mask: u8,
}

impl SwarToken {
    const fn empty() -> Self {
        Self {
            val_u64: 0,
            mask_u64: 0,
            trail_offset: 0,
            trail_mask: 0,
        }
    }
}

fn build_token(path: &str) -> Option<SwarToken> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }

    let mut val = [0u8; 8];
    val[..bytes.len()].copy_from_slice(bytes);

    if bytes.len() <= 7 {
        val[bytes.len()] = b' ';
        let mut mask = [0u8; 8];
        mask[..=bytes.len()].fill(0xFF);
        return Some(SwarToken {
            val_u64: u64::from_le_bytes(val),
            mask_u64: u64::from_le_bytes(mask),
            trail_offset: 0,
            trail_mask: 0,
        });
    }

    Some(SwarToken {
        val_u64: u64::from_le_bytes(val),
        mask_u64: u64::MAX,
        trail_offset: 12,
        trail_mask: 0xFF,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HealthProbeTokens {
    live: SwarToken,
    ready: SwarToken,
    pub(super) can_use_swar: bool,
}

impl HealthProbeTokens {
    pub(super) fn from_paths(liveness_path: &str, readiness_path: &str) -> Self {
        match (build_token(liveness_path), build_token(readiness_path)) {
            (Some(live), Some(ready)) => Self {
                live,
                ready,
                can_use_swar: true,
            },
            _ => Self {
                live: SwarToken::empty(),
                ready: SwarToken::empty(),
                can_use_swar: false,
            },
        }
    }
}

pub(super) type RequestHead = [u8; 16];

const GET_METHOD: u32 = 0x2054_4547;

#[cfg(test)]
fn pad_head(req_buf: &[u8]) -> RequestHead {
    let mut head = [0u8; 16];
    let n = req_buf.len().min(16);
    head[..n].copy_from_slice(&req_buf[..n]);
    head
}

#[inline(always)]
fn health_flags(state: &HealthState) -> (u32, u32) {
    let bits = state.bits() as u32;
    let live_ok = bits & 1;
    let ready_ok = (bits >> 1) & !(bits >> 2) & 1;
    (live_ok, ready_ok)
}

#[inline(always)]
fn eval_swar_64(
    head: &RequestHead,
    state: &HealthState,
    tokens: &HealthProbeTokens,
) -> &'static [u8] {
    let method_ok = (u32::from_le_bytes([head[0], head[1], head[2], head[3]]) == GET_METHOD) as u32;
    let word = u64::from_le_bytes([
        head[4], head[5], head[6], head[7], head[8], head[9], head[10], head[11],
    ]);

    let diff_live = (word ^ tokens.live.val_u64) & tokens.live.mask_u64;
    let trail_live =
        (head[(tokens.live.trail_offset & 15) as usize] ^ b' ') & tokens.live.trail_mask;
    let m_live = ((diff_live == 0) as u32) & ((trail_live == 0) as u32) & method_ok;

    let diff_ready = (word ^ tokens.ready.val_u64) & tokens.ready.mask_u64;
    let trail_ready =
        (head[(tokens.ready.trail_offset & 15) as usize] ^ b' ') & tokens.ready.trail_mask;
    let m_ready = ((diff_ready == 0) as u32) & ((trail_ready == 0) as u32) & method_ok;

    let probe_match = m_live | m_ready;
    let (live_ok, ready_ok) = health_flags(state);
    let probe_ok = (m_live & live_ok) | (m_ready & ready_ok);

    get_wire_response((2 - probe_match - probe_ok) as usize)
}

#[inline(always)]
fn eval_swar_32x2(
    head: &RequestHead,
    state: &HealthState,
    tokens: &HealthProbeTokens,
) -> &'static [u8] {
    let method_ok = (u32::from_le_bytes([head[0], head[1], head[2], head[3]]) == GET_METHOD) as u32;
    let lo = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let hi = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);

    let diff_live = ((lo ^ tokens.live.val_u64 as u32) & tokens.live.mask_u64 as u32)
        | ((hi ^ (tokens.live.val_u64 >> 32) as u32) & (tokens.live.mask_u64 >> 32) as u32);
    let trail_live =
        (head[(tokens.live.trail_offset & 15) as usize] ^ b' ') & tokens.live.trail_mask;
    let m_live = ((diff_live == 0) as u32) & ((trail_live == 0) as u32) & method_ok;

    let diff_ready = ((lo ^ tokens.ready.val_u64 as u32) & tokens.ready.mask_u64 as u32)
        | ((hi ^ (tokens.ready.val_u64 >> 32) as u32) & (tokens.ready.mask_u64 >> 32) as u32);
    let trail_ready =
        (head[(tokens.ready.trail_offset & 15) as usize] ^ b' ') & tokens.ready.trail_mask;
    let m_ready = ((diff_ready == 0) as u32) & ((trail_ready == 0) as u32) & method_ok;

    let probe_match = m_live | m_ready;
    let (live_ok, ready_ok) = health_flags(state);
    let probe_ok = (m_live & live_ok) | (m_ready & ready_ok);

    get_wire_response((2 - probe_match - probe_ok) as usize)
}

#[inline(always)]
pub(super) fn eval_swar(
    head: &RequestHead,
    state: &HealthState,
    tokens: &HealthProbeTokens,
) -> &'static [u8] {
    if cfg!(target_pointer_width = "64") {
        eval_swar_64(head, state, tokens)
    } else {
        eval_swar_32x2(head, state, tokens)
    }
}

#[inline(always)]
pub(super) fn eval_fallback(
    req_buf: &[u8],
    state: &HealthState,
    config: &HealthProbeConfig,
) -> &'static [u8] {
    let req_str = std::str::from_utf8(req_buf).unwrap_or("");
    let line = req_str.lines().next().unwrap_or("");
    let mut parts = line.split_whitespace();
    if parts.next().unwrap_or("") != "GET" {
        return get_wire_response(2);
    }
    let path = parts.next().unwrap_or("");
    if path == config.liveness_path {
        return get_wire_response(usize::from(!state.is_live()));
    }
    if path == config.readiness_path {
        return get_wire_response(usize::from(!(state.is_ready() && !state.is_draining())));
    }
    get_wire_response(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_both(req: &[u8], state: &HealthState, tokens: &HealthProbeTokens) -> &'static [u8] {
        let head = pad_head(req);
        let a = eval_swar_64(&head, state, tokens);
        let b = eval_swar_32x2(&head, state, tokens);
        assert_eq!(a, b);
        a
    }

    #[test]
    fn eval_swar_paths() {
        assert_eq!(WIRE_RESPONSES.raw.len(), 195);
        assert_eq!(get_wire_response(0), RESP_200);
        assert_eq!(get_wire_response(1), RESP_503);
        assert_eq!(get_wire_response(99), RESP_404);

        let tokens = HealthProbeTokens::from_paths("/healthz", "/readyz");
        assert!(tokens.can_use_swar);
        let state = HealthState::new();

        assert_eq!(
            eval_both(b"GET /healthz HTTP/1.1\r\n", &state, &tokens),
            RESP_200
        );
        assert_eq!(
            eval_both(b"GET /healthz/sub HTTP/1.1\r\n", &state, &tokens),
            RESP_404
        );
        assert_eq!(eval_both(b"GET /healthz", &state, &tokens), RESP_404);
        assert_eq!(
            eval_both(b"POST /healthz HTTP/1.1", &state, &tokens),
            RESP_404
        );

        state.set_live(false);
        assert_eq!(
            eval_both(b"GET /healthz HTTP/1.1\r\n", &state, &tokens),
            RESP_503
        );
        assert_eq!(
            eval_both(b"GET /readyz HTTP/1.1\r\n", &state, &tokens),
            RESP_503
        );

        state.set_ready(true);
        assert_eq!(
            eval_both(b"GET /readyz HTTP/1.1\r\n", &state, &tokens),
            RESP_200
        );

        state.set_draining(true);
        assert_eq!(
            eval_both(b"GET /readyz HTTP/1.1\r\n", &state, &tokens),
            RESP_503
        );
    }

    #[test]
    fn eval_fallback_path() {
        let config = HealthProbeConfig {
            liveness_path: "/custom/very/long/liveness/path".into(),
            readiness_path: "/custom/very/long/readiness/path".into(),
            ..Default::default()
        };
        let tokens = HealthProbeTokens::from_paths(&config.liveness_path, &config.readiness_path);
        assert!(!tokens.can_use_swar);
        let state = HealthState::new();

        assert_eq!(
            eval_fallback(
                b"GET /custom/very/long/liveness/path HTTP/1.1\r\n",
                &state,
                &config
            ),
            RESP_200
        );
        assert_eq!(
            eval_fallback(b"GET /other HTTP/1.1\r\n", &state, &config),
            RESP_404
        );
    }
}
