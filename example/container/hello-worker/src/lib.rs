#![no_std]

use core::panic::PanicInfo;

const ARENA_LEN: usize = 16_384;
const ACTION_RESPOND: i32 = 1;
const OP_RESPOND: u8 = 4;
const OP_RESP_HEADER_SET: u8 = 7;

#[unsafe(link_section = "velda_meta")]
#[used]
static VELDA_META: [u8; 16] = [b'V', b'L', b'D', b'M', 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

static mut ARENA: [u8; ARENA_LEN] = [0; ARENA_LEN];

#[link(wasm_import_module = "velda")]
unsafe extern "C" {
    fn header_get(name_ptr: i32, name_len: i32, out_ptr: i32, out_cap: i32) -> i32;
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
        let path_ptr = read_u32(base.add(12)) as usize as *const u8;
        let path_len = (read_u32(base.add(16)) as usize).min(256);
        let mut_ptr = read_u32(base.add(52)) as usize as *mut u8;
        let mut_cap = read_u32(base.add(56)) as usize;

        let mut user_buf = [0u8; 64];
        let hdr_name = b"x-user";
        let got = header_get(
            hdr_name.as_ptr() as i32,
            hdr_name.len() as i32,
            user_buf.as_mut_ptr() as i32,
            user_buf.len() as i32,
        );
        let user: &[u8] = if got > 0 {
            &user_buf[..(got as usize).min(user_buf.len())]
        } else {
            b"anonymous"
        };

        let path = core::slice::from_raw_parts(path_ptr, path_len);

        let mut body = [0u8; 512];
        let mut blen = 0usize;
        blen = push_bytes(
            &mut body,
            blen,
            b"{\"message\":\"hello from velda edge\",\"path\":\"",
        );
        blen = push_json_safe(&mut body, blen, path);
        blen = push_bytes(&mut body, blen, b"\",\"user\":\"");
        blen = push_json_safe(&mut body, blen, user);
        blen = push_bytes(&mut body, blen, b"\"}");

        let mut cur = 0usize;
        cur = write_resp_header(mut_ptr, mut_cap, cur, b"x-powered-by", b"velda-container");
        cur = write_respond(mut_ptr, mut_cap, cur, 200, &body[..blen]);
        write_u32(base.add(60), cur as u32);
    }

    ACTION_RESPOND
}

#[inline]
unsafe fn read_u32(ptr: *const u8) -> u32 {
    // SAFETY: Caller guarantees `ptr` points within the 96-byte CtxHeader.
    let bytes = unsafe { *(ptr as *const [u8; 4]) };
    u32::from_le_bytes(bytes)
}

#[inline]
unsafe fn write_u32(ptr: *mut u8, val: u32) {
    // SAFETY: Caller guarantees `ptr` points within the 96-byte CtxHeader.
    unsafe { *(ptr as *mut [u8; 4]) = val.to_le_bytes() };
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

unsafe fn write_resp_header(buf: *mut u8, cap: usize, cur: usize, key: &[u8], val: &[u8]) -> usize {
    let needed = 1 + 4 + key.len() + val.len();
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked above against `cap`.
    unsafe {
        *buf.add(cur) = OP_RESP_HEADER_SET;
        let kl = (key.len() as u16).to_le_bytes();
        let vl = (val.len() as u16).to_le_bytes();
        core::ptr::copy_nonoverlapping(kl.as_ptr(), buf.add(cur + 1), 2);
        core::ptr::copy_nonoverlapping(vl.as_ptr(), buf.add(cur + 3), 2);
        core::ptr::copy_nonoverlapping(key.as_ptr(), buf.add(cur + 5), key.len());
        core::ptr::copy_nonoverlapping(val.as_ptr(), buf.add(cur + 5 + key.len()), val.len());
    }
    cur + needed
}

unsafe fn write_respond(buf: *mut u8, cap: usize, cur: usize, status: u16, body: &[u8]) -> usize {
    let needed = 1 + 6 + body.len();
    if cur + needed > cap {
        return cur;
    }
    // SAFETY: Bounds checked above against `cap`.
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
