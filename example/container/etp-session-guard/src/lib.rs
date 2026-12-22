#![no_std]

use core::panic::PanicInfo;

const ARENA_LEN: usize = 32_768;

const ACTION_CONTINUE: i32 = 0;
const ACTION_RESPOND: i32 = 1;

const OP_HEADER_SET: u8 = 1;
const OP_HEADER_DEL: u8 = 2;
const OP_RESPOND: u8 = 4;
const OP_RESP_HEADER_SET: u8 = 7;

const ETP_VERB_GET: u16 = 1;
const ETP_VERB_INCR: u16 = 4;
const ETP_VERB_EXPIRE: u16 = 5;

const ETP_STATUS_OK: u16 = 0;
const ETP_STATUS_NOT_FOUND: u16 = 1;

#[unsafe(link_section = "velda_meta")]
#[used]
static VELDA_META: [u8; 16] = [b'V', b'L', b'D', b'M', 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

static mut ARENA: [u8; ARENA_LEN] = [0; ARENA_LEN];

#[link(wasm_import_module = "velda")]
unsafe extern "C" {
    fn header_get(name_ptr: i32, name_len: i32, out_ptr: i32, out_cap: i32) -> i32;
    fn etp_call(binding_idx: i32, req_ptr: i32, req_len: i32, out_ptr: i32, out_cap: i32) -> i32;
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[unsafe(no_mangle)]
pub extern "C" fn velda_arena_ptr() -> i32 {
    (&raw const ARENA) as usize as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn velda_arena_len() -> i32 {
    ARENA_LEN as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn velda_handle(arena_ptr: i32) -> i32 {
    // SAFETY: Host passes the arena base returned by `velda_arena_ptr()` with initialized 96-byte CtxHeader.
    unsafe {
        let base = arena_ptr as usize as *mut u8;
        let path = read_ctx_slice(base, 12, 16, 256);
        let client_ip = read_ctx_slice(base, 28, 32, 64);
        let mut_ptr = read_u32(base.add(52)) as usize as *mut u8;
        let mut_cap = read_u32(base.add(56)) as usize;
        let log_ptr = read_u32(base.add(64)) as usize as *mut u8;
        let log_cap = read_u32(base.add(68)) as usize;
        let env_ptr = read_u32(base.add(80)) as usize as *const u8;
        let env_len = read_u32(base.add(84)) as usize;
        let etp_ptr = read_u32(base.add(88)) as usize as *const u8;
        let etp_len = read_u32(base.add(92)) as usize;

        let mut log_cur = 0usize;
        let mut mut_cur = 0usize;

        let env_table = if env_len > 0 && !env_ptr.is_null() {
            core::slice::from_raw_parts(env_ptr, env_len)
        } else {
            &[]
        };
        let etp_table = if etp_len > 0 && !etp_ptr.is_null() {
            core::slice::from_raw_parts(etp_ptr, etp_len)
        } else {
            &[]
        };

        let etp_id = lookup_env(env_table, b"ETP_CACHE_ID").unwrap_or(b"valkey-edge");
        let sess_hdr = lookup_env(env_table, b"SESSION_HEADER").unwrap_or(b"x-session-token");
        let key_ns = lookup_env(env_table, b"KEY_NAMESPACE").unwrap_or(b"edge");
        let window_sec = lookup_env(env_table, b"RATE_LIMIT_WINDOW_SEC").unwrap_or(b"60");
        let limit_max = lookup_env(env_table, b"RATE_LIMIT_MAX")
            .and_then(parse_u64)
            .unwrap_or(5);
        let is_middleware = lookup_env(env_table, b"ROUTE_MODE") == Some(b"middleware");

        let mut tok_buf = [0u8; 128];
        let tok_len = header_get(
            sess_hdr.as_ptr() as i32,
            sess_hdr.len() as i32,
            tok_buf.as_mut_ptr() as i32,
            tok_buf.len() as i32,
        );
        if tok_len <= 0 {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"warn event=missing_session path=",
                path,
            );
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                401,
                b"{\"error\":\"missing_session_token\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }
        let token = &tok_buf[..(tok_len as usize).min(tok_buf.len())];

        let Some((binding_idx, etp_kind)) = lookup_etp(etp_table, etp_id) else {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"error event=etp_binding_missing id=",
                etp_id,
            );
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                503,
                b"{\"error\":\"etp_binding_not_configured\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        };

        let mut sess_key = [0u8; 256];
        let mut sk_len = 0usize;
        sk_len = push_bytes(&mut sess_key, sk_len, key_ns);
        sk_len = push_bytes(&mut sess_key, sk_len, b":sess:");
        sk_len = push_bytes(&mut sess_key, sk_len, token);

        let mut etp_req = [0u8; 512];
        let mut etp_resp = [0u8; 1024];

        let req_len = encode_etp_req(&mut etp_req, ETP_VERB_GET, &sess_key[..sk_len], b"");
        let rv = etp_call(
            binding_idx as i32,
            etp_req.as_ptr() as i32,
            req_len as i32,
            etp_resp.as_mut_ptr() as i32,
            etp_resp.len() as i32,
        );
        if rv < 0 {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"error event=etp_session_call_failed id=",
                etp_id,
            );
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                503,
                b"{\"error\":\"etp_unavailable\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }

        let Some((sess_status, sess_body)) = decode_etp_resp(&etp_resp[..rv as usize]) else {
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                502,
                b"{\"error\":\"malformed_etp_response\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            return ACTION_RESPOND;
        };

        if sess_status == ETP_STATUS_NOT_FOUND {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"warn event=session_not_found path=",
                path,
            );
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                403,
                b"{\"error\":\"invalid_session\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }
        if sess_status != ETP_STATUS_OK {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"error event=etp_session_error id=",
                etp_id,
            );
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                503,
                b"{\"error\":\"etp_backend_error\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }

        let mut session_copy = [0u8; 256];
        let session_len = sess_body.len().min(session_copy.len());
        session_copy[..session_len].copy_from_slice(&sess_body[..session_len]);
        let session = &session_copy[..session_len];

        let mut rl_key = [0u8; 256];
        let mut rk_len = 0usize;
        rk_len = push_bytes(&mut rl_key, rk_len, key_ns);
        rk_len = push_bytes(&mut rl_key, rk_len, b":rl:");
        rk_len = push_bytes(&mut rl_key, rk_len, client_ip);
        rk_len = push_bytes(&mut rl_key, rk_len, b":");
        rk_len = push_bytes(&mut rl_key, rk_len, token);

        let incr_len = encode_etp_req(&mut etp_req, ETP_VERB_INCR, &rl_key[..rk_len], b"");
        let incr_rv = etp_call(
            binding_idx as i32,
            etp_req.as_ptr() as i32,
            incr_len as i32,
            etp_resp.as_mut_ptr() as i32,
            etp_resp.len() as i32,
        );
        if incr_rv < 0 {
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                503,
                b"{\"error\":\"etp_ratelimit_unavailable\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }
        let Some((incr_status, incr_body)) = decode_etp_resp(&etp_resp[..incr_rv as usize]) else {
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                502,
                b"{\"error\":\"malformed_etp_ratelimit\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            return ACTION_RESPOND;
        };
        if incr_status != ETP_STATUS_OK {
            mut_cur = write_respond(
                mut_ptr,
                mut_cap,
                mut_cur,
                503,
                b"{\"error\":\"etp_ratelimit_error\"}",
            );
            write_u32(base.add(60), mut_cur as u32);
            return ACTION_RESPOND;
        }

        let used = parse_u64(incr_body).unwrap_or(1);
        if used == 1 {
            let exp_len =
                encode_etp_req(&mut etp_req, ETP_VERB_EXPIRE, &rl_key[..rk_len], window_sec);
            let _ = etp_call(
                binding_idx as i32,
                etp_req.as_ptr() as i32,
                exp_len as i32,
                etp_resp.as_mut_ptr() as i32,
                etp_resp.len() as i32,
            );
        }

        let mut limit_buf = [0u8; 20];
        let limit_str = fmt_u64(limit_max, &mut limit_buf);
        let mut used_buf = [0u8; 20];
        let used_str = fmt_u64(used, &mut used_buf);
        let remaining = limit_max.saturating_sub(used);
        let mut rem_buf = [0u8; 20];
        let rem_str = fmt_u64(remaining, &mut rem_buf);

        if used > limit_max {
            log_cur = append_log(
                log_ptr,
                log_cap,
                log_cur,
                b"warn event=rate_limited ip=",
                client_ip,
            );
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_RESP_HEADER_SET,
                b"retry-after",
                window_sec,
            );
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_RESP_HEADER_SET,
                b"x-ratelimit-limit",
                limit_str,
            );
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_RESP_HEADER_SET,
                b"x-ratelimit-remaining",
                b"0",
            );

            let mut body = [0u8; 256];
            let mut blen = 0usize;
            blen = push_bytes(
                &mut body,
                blen,
                b"{\"error\":\"rate_limit_exceeded\",\"used\":",
            );
            blen = push_bytes(&mut body, blen, used_str);
            blen = push_bytes(&mut body, blen, b",\"limit\":");
            blen = push_bytes(&mut body, blen, limit_str);
            blen = push_bytes(&mut body, blen, b",\"retry_after_sec\":");
            blen = push_bytes(&mut body, blen, window_sec);
            blen = push_bytes(&mut body, blen, b"}");

            mut_cur = write_respond(mut_ptr, mut_cap, mut_cur, 429, &body[..blen]);
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_RESPOND;
        }

        log_cur = append_log(log_ptr, log_cap, log_cur, b"info event=allowed path=", path);

        if is_middleware {
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_HEADER_SET,
                b"x-velda-session",
                session,
            );
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_HEADER_SET,
                b"x-ratelimit-limit",
                limit_str,
            );
            mut_cur = write_kv_op(
                mut_ptr,
                mut_cap,
                mut_cur,
                OP_HEADER_SET,
                b"x-ratelimit-remaining",
                rem_str,
            );
            mut_cur = write_del_op(mut_ptr, mut_cap, mut_cur, sess_hdr);
            write_u32(base.add(60), mut_cur as u32);
            write_u32(base.add(72), log_cur as u32);
            return ACTION_CONTINUE;
        }

        mut_cur = write_kv_op(
            mut_ptr,
            mut_cap,
            mut_cur,
            OP_RESP_HEADER_SET,
            b"x-ratelimit-limit",
            limit_str,
        );
        mut_cur = write_kv_op(
            mut_ptr,
            mut_cap,
            mut_cur,
            OP_RESP_HEADER_SET,
            b"x-ratelimit-remaining",
            rem_str,
        );
        mut_cur = write_kv_op(
            mut_ptr,
            mut_cap,
            mut_cur,
            OP_RESP_HEADER_SET,
            b"x-velda-etp",
            etp_id,
        );

        let mut body = [0u8; 768];
        let mut blen = 0usize;
        blen = push_bytes(&mut body, blen, b"{\"ok\":true,\"path\":\"");
        blen = push_json_safe(&mut body, blen, path);
        blen = push_bytes(&mut body, blen, b"\",\"client_ip\":\"");
        blen = push_json_safe(&mut body, blen, client_ip);
        blen = push_bytes(&mut body, blen, b"\",\"etp\":{\"id\":\"");
        blen = push_json_safe(&mut body, blen, etp_id);
        blen = push_bytes(&mut body, blen, b"\",\"kind\":\"");
        blen = push_json_safe(&mut body, blen, etp_kind);
        blen = push_bytes(&mut body, blen, b"\"},\"session\":\"");
        blen = push_json_safe(&mut body, blen, session);
        blen = push_bytes(&mut body, blen, b"\",\"rate_limit\":{\"used\":");
        blen = push_bytes(&mut body, blen, used_str);
        blen = push_bytes(&mut body, blen, b",\"limit\":");
        blen = push_bytes(&mut body, blen, limit_str);
        blen = push_bytes(&mut body, blen, b",\"remaining\":");
        blen = push_bytes(&mut body, blen, rem_str);
        blen = push_bytes(&mut body, blen, b"}}");

        mut_cur = write_respond(mut_ptr, mut_cap, mut_cur, 200, &body[..blen]);
        write_u32(base.add(60), mut_cur as u32);
        write_u32(base.add(72), log_cur as u32);
    }

    ACTION_RESPOND
}

#[inline]
unsafe fn read_u32(ptr: *const u8) -> u32 {
    // SAFETY: Caller guarantees `ptr` points within a valid 4-byte readable region.
    u32::from_le_bytes(unsafe { *(ptr as *const [u8; 4]) })
}

#[inline]
unsafe fn write_u32(ptr: *mut u8, val: u32) {
    // SAFETY: Caller guarantees `ptr` points within a valid 4-byte writable region.
    unsafe { *(ptr as *mut [u8; 4]) = val.to_le_bytes() };
}

#[inline]
unsafe fn read_ctx_slice<'a>(
    base: *const u8,
    ptr_off: usize,
    len_off: usize,
    max_len: usize,
) -> &'a [u8] {
    // SAFETY: Caller guarantees `base` is the initialized 96-byte CtxHeader.
    unsafe {
        let ptr = read_u32(base.add(ptr_off)) as usize as *const u8;
        let len = (read_u32(base.add(len_off)) as usize).min(max_len);
        if ptr.is_null() || len == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(ptr, len)
        }
    }
}

fn get_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn get_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn lookup_env<'a>(tbl: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    if tbl.len() < 4 {
        return None;
    }
    let count = get_u32_le(tbl, 0) as usize;
    for i in 0..count {
        let off = 4 + i * 16;
        if off + 16 > tbl.len() {
            return None;
        }
        let nlen = get_u32_le(tbl, off) as usize;
        let vlen = get_u32_le(tbl, off + 4) as usize;
        let noff = get_u32_le(tbl, off + 8) as usize;
        let voff = get_u32_le(tbl, off + 12) as usize;
        if nlen == key.len() && tbl.get(noff..noff + nlen) == Some(key) {
            return tbl.get(voff..voff + vlen);
        }
    }
    None
}

fn lookup_etp<'a>(tbl: &'a [u8], id: &[u8]) -> Option<(u16, &'a [u8])> {
    if tbl.len() < 4 {
        return None;
    }
    let count = get_u32_le(tbl, 0) as usize;
    for i in 0..count {
        let off = 4 + i * 16;
        if off + 16 > tbl.len() {
            return None;
        }
        let id_off = get_u32_le(tbl, off) as usize;
        let id_len = get_u16_le(tbl, off + 4) as usize;
        let kind_len = get_u16_le(tbl, off + 6) as usize;
        let kind_off = get_u32_le(tbl, off + 8) as usize;
        let binding_idx = get_u16_le(tbl, off + 12);
        if id_len == id.len() && tbl.get(id_off..id_off + id_len) == Some(id) {
            let kind = tbl.get(kind_off..kind_off + kind_len)?;
            return Some((binding_idx, kind));
        }
    }
    None
}

fn encode_etp_req(dst: &mut [u8], verb: u16, target: &[u8], body: &[u8]) -> usize {
    let total = 16 + target.len() + body.len();
    if total > dst.len() {
        return 0;
    }
    dst[0..2].copy_from_slice(&verb.to_le_bytes());
    dst[2..4].copy_from_slice(&0u16.to_le_bytes());
    dst[4..8].copy_from_slice(&(target.len() as u32).to_le_bytes());
    dst[8..12].copy_from_slice(&0u32.to_le_bytes());
    dst[12..16].copy_from_slice(&(body.len() as u32).to_le_bytes());
    dst[16..16 + target.len()].copy_from_slice(target);
    dst[16 + target.len()..total].copy_from_slice(body);
    total
}

fn decode_etp_resp(buf: &[u8]) -> Option<(u16, &[u8])> {
    if buf.len() < 12 {
        return None;
    }
    let status = get_u16_le(buf, 0);
    let meta_count = get_u32_le(buf, 4) as usize;
    let body_len = get_u32_le(buf, 8) as usize;
    let mut cur = 12usize;
    for _ in 0..meta_count {
        if cur + 6 > buf.len() {
            return None;
        }
        let klen = get_u16_le(buf, cur) as usize;
        let vlen = get_u32_le(buf, cur + 2) as usize;
        cur = cur.checked_add(6)?.checked_add(klen)?.checked_add(vlen)?;
        if cur > buf.len() {
            return None;
        }
    }
    let body = buf.get(cur..cur.checked_add(body_len)?)?;
    Some((status, body))
}

fn parse_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let mut val = 0u64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(val)
}

fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    if n == 0 {
        buf[19] = b'0';
        return &buf[19..];
    }
    let mut i = 20usize;
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    &buf[i..]
}

fn push_bytes(dst: &mut [u8], pos: usize, src: &[u8]) -> usize {
    let n = src.len().min(dst.len().saturating_sub(pos));
    dst[pos..pos + n].copy_from_slice(&src[..n]);
    pos + n
}

fn push_json_safe(dst: &mut [u8], mut pos: usize, src: &[u8]) -> usize {
    for &b in src {
        if pos >= dst.len() {
            break;
        }
        if b == b'"' || b == b'\\' || b < 0x20 {
            continue;
        }
        dst[pos] = b;
        pos += 1;
    }
    pos
}

unsafe fn append_log(buf: *mut u8, cap: usize, cur: usize, prefix: &[u8], val: &[u8]) -> usize {
    if buf.is_null() || cap == 0 {
        return cur;
    }
    let needed = prefix.len() + val.len() + 1;
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked against `cap` above.
    unsafe {
        core::ptr::copy_nonoverlapping(prefix.as_ptr(), buf.add(cur), prefix.len());
        core::ptr::copy_nonoverlapping(val.as_ptr(), buf.add(cur + prefix.len()), val.len());
        *buf.add(cur + prefix.len() + val.len()) = b'\n';
    }
    cur + needed
}

unsafe fn write_kv_op(
    buf: *mut u8,
    cap: usize,
    cur: usize,
    op: u8,
    key: &[u8],
    val: &[u8],
) -> usize {
    let needed = 1 + 4 + key.len() + val.len();
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked against `cap` above.
    unsafe {
        *buf.add(cur) = op;
        let kl = (key.len() as u16).to_le_bytes();
        let vl = (val.len() as u16).to_le_bytes();
        core::ptr::copy_nonoverlapping(kl.as_ptr(), buf.add(cur + 1), 2);
        core::ptr::copy_nonoverlapping(vl.as_ptr(), buf.add(cur + 3), 2);
        core::ptr::copy_nonoverlapping(key.as_ptr(), buf.add(cur + 5), key.len());
        core::ptr::copy_nonoverlapping(val.as_ptr(), buf.add(cur + 5 + key.len()), val.len());
    }
    cur + needed
}

unsafe fn write_del_op(buf: *mut u8, cap: usize, cur: usize, key: &[u8]) -> usize {
    let needed = 1 + 2 + key.len();
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked against `cap` above.
    unsafe {
        *buf.add(cur) = OP_HEADER_DEL;
        let kl = (key.len() as u16).to_le_bytes();
        core::ptr::copy_nonoverlapping(kl.as_ptr(), buf.add(cur + 1), 2);
        core::ptr::copy_nonoverlapping(key.as_ptr(), buf.add(cur + 3), key.len());
    }
    cur + needed
}

unsafe fn write_respond(buf: *mut u8, cap: usize, cur: usize, status: u16, body: &[u8]) -> usize {
    let needed = 1 + 6 + body.len();
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked against `cap` above.
    unsafe {
        *buf.add(cur) = OP_RESPOND;
        let st = status.to_le_bytes();
        let bl = (body.len() as u32).to_le_bytes();
        core::ptr::copy_nonoverlapping(st.as_ptr(), buf.add(cur + 1), 2);
        core::ptr::copy_nonoverlapping(bl.as_ptr(), buf.add(cur + 3), 4);
        core::ptr::copy_nonoverlapping(body.as_ptr(), buf.add(cur + 7), body.len());
    }
    cur + needed
}
