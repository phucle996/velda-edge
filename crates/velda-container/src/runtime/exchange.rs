use bytes::Bytes;
use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, Body, HeaderWorkspace, L7Response};

use crate::abi::meta::VeldaMeta;
use crate::runtime::{ContainerFailMode, ContainerInstance, RequestInput};

pub const CTX_HEADER_LEN: usize = 96;
pub const META_SCRATCH_LEN: usize = 4096;
pub const MIN_MUT_LOG_LEN: usize = 4096;

pub const PHASE_PRE_ROUTE: u32 = 0;
pub const PHASE_PRE_UPSTREAM: u32 = 1;
pub const PHASE_POST_RESPONSE: u32 = 2;

pub const ACTION_CONTINUE: i32 = 0;
pub const ACTION_RESPOND: i32 = 1;
pub const ACTION_REJECT: i32 = 2;

pub const OP_HEADER_SET: u8 = 1;
pub const OP_HEADER_DEL: u8 = 2;
pub const OP_BODY_SET: u8 = 3;
pub const OP_RESPOND: u8 = 4;
pub const OP_REJECT: u8 = 5;
pub const OP_SET_STATUS: u8 = 6;
pub const OP_RESP_HEADER_SET: u8 = 7;

#[inline(always)]
pub(crate) fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

#[inline(always)]
pub(crate) fn get_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline(always)]
fn get_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[cold]
#[inline(never)]
pub(crate) fn fail_action(fail_mode: ContainerFailMode, phase: u32) -> Action {
    if phase == PHASE_POST_RESPONSE || fail_mode == ContainerFailMode::FailOpen {
        Action::Continue
    } else {
        Action::Respond(L7Response::from_bytes(
            StatusCode::INTERNAL_SERVER_ERROR,
            Bytes::from_static(b"Container Plugin Execution Error"),
        ))
    }
}

/// Prepares the guest exchange arena (`CtxHeader` + meta scratch + optional cloned headers/body)
/// for an HTTP invocation. Returns `Err(())` if cloned headers overflow `meta.header_max_bytes`.
pub(crate) fn prepare_request_arena(
    inst: &mut ContainerInstance,
    meta: VeldaMeta,
    input: &RequestInput<'_>,
    headers: &HeaderWorkspace,
    body: &Body,
) -> Result<(), ()> {
    inst.arena.clear_dirty_tracking();
    let arena_ptr = inst.arena_ptr;
    let arena_len = inst.arena_len;
    let header_off = inst.header_off;
    let body_off = inst.body_off;
    let body_cap = inst.body_cap;
    let mut_log_off = inst.mut_log_off;
    let mut_log_cap = inst.mut_log_cap;
    let log_buf_off = inst.arena.log_buf_off;
    let log_buf_cap = inst.arena.log_buf_cap;
    let env_buf_off = inst.arena.env_buf_off;
    let env_buf_len = inst.arena.env_buf_len;
    let etp_buf_off = inst.arena.etp_buf_off;
    let etp_buf_len = inst.arena.etp_buf_len;

    let mut hdr_overflow = false;
    {
        if inst.prev_log_len > 0 && log_buf_cap > 0 {
            let clear_len = inst.prev_log_len.min(log_buf_cap);
            inst.arena.log_buf_mut()[..clear_len].fill(0);
            inst.prev_log_len = 0;
        }
        let arena_slice = inst.arena.active_linear_range_mut(arena_ptr, arena_len);

        let mut m_cur = CTX_HEADER_LEN;
        let m_limit = CTX_HEADER_LEN + META_SCRATCH_LEN;
        let path_off = m_cur;
        let path_len = input.path.len().min(m_limit - m_cur);
        arena_slice[m_cur..m_cur + path_len].copy_from_slice(&input.path[..path_len]);
        m_cur += path_len;

        let query_off = m_cur;
        let query_len = input.query.len().min(m_limit - m_cur);
        arena_slice[m_cur..m_cur + query_len].copy_from_slice(&input.query[..query_len]);
        m_cur += query_len;

        let ip_off = m_cur;
        let ip_len = input.client_ip.len().min(m_limit - m_cur);
        arena_slice[m_cur..m_cur + ip_len].copy_from_slice(&input.client_ip[..ip_len]);
        m_cur += ip_len;

        let curr_meta_len = m_cur - CTX_HEADER_LEN;
        if curr_meta_len < inst.prev_meta_len {
            arena_slice[CTX_HEADER_LEN + curr_meta_len..CTX_HEADER_LEN + inst.prev_meta_len]
                .fill(0);
        }
        inst.prev_meta_len = curr_meta_len;

        let curr_header_len = if meta.header_mode.is_clone() {
            let hdr_slice =
                &mut arena_slice[header_off..header_off + meta.header_max_bytes as usize];
            match encode_flat_header_table(headers, hdr_slice) {
                Some(written) => {
                    if written < inst.prev_header_len {
                        hdr_slice[written..inst.prev_header_len].fill(0);
                    }
                    inst.prev_header_len = written;
                    written
                }
                None => {
                    hdr_overflow = true;
                    0
                }
            }
        } else {
            0
        };

        let curr_body_len = if !hdr_overflow && body_cap > 0 {
            let b_slice = body.as_slice();
            let dst = &mut arena_slice[body_off..body_off + body_cap];
            dst[..b_slice.len()].copy_from_slice(b_slice);
            if b_slice.len() < inst.prev_body_len {
                dst[b_slice.len()..inst.prev_body_len].fill(0);
            }
            inst.prev_body_len = b_slice.len();
            b_slice.len()
        } else {
            0
        };

        if inst.prev_mut_len > 0 {
            let clear_len = inst.prev_mut_len.min(mut_log_cap);
            arena_slice[mut_log_off..mut_log_off + clear_len].fill(0);
            inst.prev_mut_len = 0;
        }

        put_u32(arena_slice, 0, input.phase);
        put_u32(arena_slice, 4, input.method as u32);
        put_u32(arena_slice, 8, input.status as u32);
        put_u32(arena_slice, 12, (arena_ptr + path_off) as u32);
        put_u32(arena_slice, 16, path_len as u32);
        put_u32(arena_slice, 20, (arena_ptr + query_off) as u32);
        put_u32(arena_slice, 24, query_len as u32);
        put_u32(arena_slice, 28, (arena_ptr + ip_off) as u32);
        put_u32(arena_slice, 32, ip_len as u32);
        put_u32(
            arena_slice,
            36,
            if meta.header_mode.is_clone() {
                (arena_ptr + header_off) as u32
            } else {
                0
            },
        );
        put_u32(arena_slice, 40, curr_header_len as u32);
        put_u32(
            arena_slice,
            44,
            if body_cap > 0 {
                (arena_ptr + body_off) as u32
            } else {
                0
            },
        );
        put_u32(arena_slice, 48, curr_body_len as u32);
        put_u32(arena_slice, 52, (arena_ptr + mut_log_off) as u32);
        put_u32(arena_slice, 56, mut_log_cap as u32);
        put_u32(arena_slice, 60, 0);
        put_u32(
            arena_slice,
            64,
            if log_buf_cap > 0 {
                log_buf_off as u32
            } else {
                0
            },
        );
        put_u32(arena_slice, 68, log_buf_cap as u32);
        put_u32(arena_slice, 72, 0);
        put_u32(arena_slice, 76, 0);
        put_u32(
            arena_slice,
            80,
            if env_buf_len > 0 {
                env_buf_off as u32
            } else {
                0
            },
        );
        put_u32(arena_slice, 84, env_buf_len as u32);
        put_u32(
            arena_slice,
            88,
            if etp_buf_len > 0 {
                etp_buf_off as u32
            } else {
                0
            },
        );
        put_u32(arena_slice, 92, etp_buf_len as u32);
    }

    if hdr_overflow { Err(()) } else { Ok(()) }
}

#[inline(never)]
fn encode_flat_header_table(headers: &HeaderWorkspace, dst: &mut [u8]) -> Option<usize> {
    let count = headers.len();
    let tags = headers.tags_raw();
    let tags_aligned = (count + 3) & !3;
    let entries_off = 8 + tags_aligned;
    let pool_off = entries_off + count * 12;
    if pool_off > dst.len() {
        return None;
    }

    put_u32(dst, 0, count as u32);
    put_u32(dst, 4, pool_off as u32);
    dst[8..8 + count].copy_from_slice(&tags[..count]);
    if tags_aligned > count {
        dst[8 + count..8 + tags_aligned].fill(0);
    }

    let mut cursor = pool_off;
    for (idx, (name, value)) in headers.iter().enumerate() {
        let nb = name.as_str().as_bytes();
        let vb = value.as_bytes();
        let needed = nb.len() + vb.len();
        if cursor + needed > dst.len()
            || nb.len() > u16::MAX as usize
            || vb.len() > u16::MAX as usize
        {
            return None;
        }
        let n_off = cursor as u32;
        dst[cursor..cursor + nb.len()].copy_from_slice(nb);
        cursor += nb.len();
        let v_off = cursor as u32;
        dst[cursor..cursor + vb.len()].copy_from_slice(vb);
        cursor += vb.len();

        let e_off = entries_off + idx * 12;
        put_u32(dst, e_off, n_off);
        put_u32(dst, e_off + 4, v_off);
        dst[e_off + 8..e_off + 10].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        dst[e_off + 10..e_off + 12].copy_from_slice(&(vb.len() as u16).to_le_bytes());
    }
    Some(cursor)
}

#[cold]
#[inline(never)]
pub(crate) fn flush_container_logs(
    raw_log: &[u8],
    start_ns: u64,
    request_id: u128,
    truncated: bool,
    emit_log_store: bool,
    capture_logs: bool,
) -> Vec<String> {
    let ts_ms = start_ns / 1_000_000;
    if emit_log_store {
        let store = velda_observability::global_container_log_store();
        if store.has_subscribers() {
            store.emit(ts_ms, request_id, raw_log, truncated);
        }
    }
    if capture_logs {
        velda_observability::format_container_log_lines(ts_ms, request_id, raw_log)
    } else {
        Vec::new()
    }
}

#[inline(never)]
pub(crate) fn apply_mutation_log(
    log: &[u8],
    meta: VeldaMeta,
    phase: u32,
    action_code: i32,
    headers: &mut HeaderWorkspace,
    body: &mut Body,
    mut out_status: Option<&mut StatusCode>,
) -> Action {
    let mut respond_status: Option<StatusCode> = None;
    let mut respond_body: Option<Bytes> = None;
    let mut respond_headers: Vec<(HeaderName, HeaderValue)> = Vec::new();
    let mut respond_has_content_type = false;
    let mut respond_json = false;
    let mut reject_status: Option<StatusCode> = None;
    let mut reject_msg: Option<Bytes> = None;

    let mut cur = 0usize;
    while cur < log.len() {
        let op = log[cur];
        cur += 1;
        match op {
            OP_HEADER_SET => {
                if cur + 4 > log.len() {
                    break;
                }
                let klen = get_u16(log, cur) as usize;
                let vlen = get_u16(log, cur + 2) as usize;
                cur += 4;
                if cur + klen + vlen > log.len() {
                    break;
                }
                let k_bytes = &log[cur..cur + klen];
                let v_bytes = &log[cur + klen..cur + klen + vlen];
                cur += klen + vlen;
                if meta.header_mode.is_mut()
                    && let (Ok(name), Ok(val)) = (
                        HeaderName::from_bytes(k_bytes),
                        HeaderValue::from_bytes(v_bytes),
                    )
                    && !headers.is_bypass(&name)
                {
                    headers.insert(name, val);
                }
            }
            OP_HEADER_DEL => {
                if cur + 2 > log.len() {
                    break;
                }
                let klen = get_u16(log, cur) as usize;
                cur += 2;
                if cur + klen > log.len() {
                    break;
                }
                let k_bytes = &log[cur..cur + klen];
                cur += klen;
                if meta.header_mode.is_mut()
                    && let Ok(name) = HeaderName::from_bytes(k_bytes)
                    && !headers.is_bypass(&name)
                {
                    headers.remove(&name);
                }
            }
            OP_BODY_SET => {
                if cur + 4 > log.len() {
                    break;
                }
                let blen = get_u32(log, cur) as usize;
                cur += 4;
                if cur + blen > log.len() {
                    break;
                }
                let b_bytes = &log[cur..cur + blen];
                cur += blen;
                if meta.body_mode.is_mut() {
                    *body = Body::from_bytes(Bytes::copy_from_slice(b_bytes));
                }
            }
            OP_RESPOND => {
                if cur + 6 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                let blen = get_u32(log, cur + 2) as usize;
                cur += 6;
                if cur + blen > log.len() {
                    break;
                }
                let b_bytes = &log[cur..cur + blen];
                cur += blen;
                if let Ok(st) = StatusCode::from_u16(code) {
                    respond_status = Some(st);
                    respond_body = Some(Bytes::copy_from_slice(b_bytes));
                    respond_json = true;
                }
            }
            OP_REJECT => {
                if cur + 6 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                let mlen = get_u32(log, cur + 2) as usize;
                cur += 6;
                if cur + mlen > log.len() {
                    break;
                }
                let m_bytes = &log[cur..cur + mlen];
                cur += mlen;
                if let Ok(st) = StatusCode::from_u16(code) {
                    reject_status = Some(st);
                    reject_msg = Some(Bytes::copy_from_slice(m_bytes));
                }
            }
            OP_SET_STATUS => {
                if cur + 2 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                cur += 2;
                if phase == PHASE_POST_RESPONSE
                    && let Some(st_ref) = out_status.as_deref_mut()
                    && let Ok(st) = StatusCode::from_u16(code)
                {
                    *st_ref = st;
                }
            }
            OP_RESP_HEADER_SET => {
                if cur + 4 > log.len() {
                    break;
                }
                let klen = get_u16(log, cur) as usize;
                let vlen = get_u16(log, cur + 2) as usize;
                cur += 4;
                if cur + klen + vlen > log.len() {
                    break;
                }
                let k_bytes = &log[cur..cur + klen];
                let v_bytes = &log[cur + klen..cur + klen + vlen];
                cur += klen + vlen;
                if respond_headers.len() < 128
                    && let (Ok(name), Ok(val)) = (
                        HeaderName::from_bytes(k_bytes),
                        HeaderValue::from_bytes(v_bytes),
                    )
                    && !headers.is_bypass(&name)
                {
                    if name == http::header::CONTENT_TYPE {
                        respond_has_content_type = true;
                    }
                    respond_headers.push((name, val));
                }
            }
            _ => break,
        }
    }

    match action_code {
        ACTION_CONTINUE => Action::Continue,
        ACTION_RESPOND if phase != PHASE_POST_RESPONSE => {
            let st = respond_status.unwrap_or(StatusCode::OK);
            let b = respond_body.unwrap_or_default();
            let has_body = !b.is_empty();
            let mut resp = L7Response::from_bytes(st, b);
            for (name, val) in respond_headers {
                if !resp.headers.is_bypass(&name) {
                    resp.headers.append(name, val);
                }
            }
            if respond_json && !respond_has_content_type && has_body {
                resp.headers.insert(
                    HeaderName::from_static("content-type"),
                    HeaderValue::from_static("application/json"),
                );
            }
            Action::Respond(resp)
        }
        ACTION_REJECT if phase != PHASE_POST_RESPONSE => {
            let st = reject_status.unwrap_or(StatusCode::FORBIDDEN);
            let b = reject_msg.unwrap_or_else(|| Bytes::from_static(b"Forbidden"));
            Action::Respond(L7Response::from_bytes(st, b))
        }
        _ => Action::Continue,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::meta::{BodyMode, HeaderMode};

    fn push_kv(log: &mut Vec<u8>, op: u8, k: &[u8], v: &[u8]) {
        log.push(op);
        log.extend_from_slice(&(k.len() as u16).to_le_bytes());
        log.extend_from_slice(&(v.len() as u16).to_le_bytes());
        log.extend_from_slice(k);
        log.extend_from_slice(v);
    }

    #[test]
    fn bypass_headers_immutable_to_container() {
        let mut ws = HeaderWorkspace::empty(8);
        ws.insert_bypass(
            HeaderName::from_static("x-request-id"),
            HeaderValue::from_static("orig-rid"),
        );
        ws.insert(
            HeaderName::from_static("x-normal"),
            HeaderValue::from_static("before"),
        );

        let mut log = Vec::new();
        push_kv(&mut log, OP_HEADER_SET, b"x-request-id", b"spoofed");
        log.push(OP_HEADER_DEL);
        log.extend_from_slice(&(12u16).to_le_bytes());
        log.extend_from_slice(b"x-request-id");
        push_kv(&mut log, OP_HEADER_SET, b"x-normal", b"after");
        push_kv(&mut log, OP_RESP_HEADER_SET, b"x-request-id", b"spoofed");
        push_kv(&mut log, OP_RESP_HEADER_SET, b"x-custom", b"ok");
        log.push(OP_RESPOND);
        log.extend_from_slice(&200u16.to_le_bytes());
        log.extend_from_slice(&2u32.to_le_bytes());
        log.extend_from_slice(b"{}");

        let meta = VeldaMeta {
            abi_version: 1,
            header_mode: HeaderMode::RefMut,
            body_mode: BodyMode::None,
            header_max_bytes: 0,
            body_max_bytes: 0,
        };
        let mut body = Body::Empty;
        let act = apply_mutation_log(
            &log,
            meta,
            PHASE_PRE_UPSTREAM,
            ACTION_RESPOND,
            &mut ws,
            &mut body,
            None,
        );

        assert_eq!(ws.get("x-request-id").unwrap(), "orig-rid");
        assert!(ws.is_bypass("x-request-id"));
        assert_eq!(ws.get("x-normal").unwrap(), "after");

        let Action::Respond(resp) = act else {
            panic!("expected Action::Respond");
        };
        assert_ne!(resp.headers.get("x-request-id").unwrap(), "spoofed");
        assert!(resp.headers.is_bypass("x-request-id"));
        assert_eq!(resp.headers.get("x-custom").unwrap(), "ok");
    }
}
