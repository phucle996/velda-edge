use std::path::Path;
use std::process::Command;
use std::time::Instant;

use base64::Engine as _;
use serde::Serialize;
use sha2::{Digest, Sha256};
use velda_plugin::custom::{
    BodyMode, HeaderMode, VeldaMeta, embed_velda_meta_section, precompile_wasm_to_vldc,
    validate_wasm_binary,
};

use crate::directives::{check_static_source_guard, parse_mandatory_directives};

#[derive(Debug, Clone, Serialize)]
pub struct ToolchainInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub mode: &'static str,
    pub ready: bool,
    pub version: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompileResult {
    pub ok: bool,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<VeldaMeta>,
    pub raw_size_bytes: usize,
    pub compressed_size_bytes: usize,
    pub cwasm_size_bytes: usize,
    pub compile_ms: u64,
    pub aot_compile_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wasm_zstd_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn probe_toolchains() -> Vec<ToolchainInfo> {
    let rust_ready = probe_rust_wasm32();
    let clang_ver = probe_cmd("clang", &["--version"]);
    let tinygo_ver = probe_cmd("tinygo", &["version"]);
    let zig_ver = probe_cmd("zig", &["version"]);
    let asc_ver = probe_cmd("asc", &["--version"]);

    vec![
        ToolchainInfo {
            id: "rust",
            name: "Rust (wasm32-unknown-unknown)",
            mode: "source",
            ready: rust_ready.0,
            version: rust_ready.1,
            note: if rust_ready.0 {
                "Zero-std freestanding Wasm32 + compile-time directive capability checks".into()
            } else {
                "Install target: rustup target add wasm32-unknown-unknown".into()
            },
        },
        ToolchainInfo {
            id: "wat",
            name: "WebAssembly Text (WAT)",
            mode: "source",
            ready: true,
            version: "built-in (wat 1.264)".into(),
            note: "Built-in zero-dependency WAT assembler with directive & velda_meta injection"
                .into(),
        },
        ToolchainInfo {
            id: "c",
            name: "C (Clang wasm32)",
            mode: "source",
            ready: clang_ver.is_some(),
            version: clang_ver.clone().unwrap_or_else(|| "not installed".into()),
            note: if clang_ver.is_some() {
                "Freestanding clang --target=wasm32 -O3 -nostdlib".into()
            } else {
                "Install clang + lld on Control Plane host to enable inline C compilation".into()
            },
        },
        ToolchainInfo {
            id: "tinygo",
            name: "Go (TinyGo wasm-unknown)",
            mode: "source",
            ready: tinygo_ver.is_some(),
            version: tinygo_ver.clone().unwrap_or_else(|| "not installed".into()),
            note: if tinygo_ver.is_some() {
                "Freestanding TinyGo wasm-unknown".into()
            } else {
                "Install tinygo on Control Plane host or upload compiled .wasm binary".into()
            },
        },
        ToolchainInfo {
            id: "zig",
            name: "Zig (wasm32-freestanding)",
            mode: "source",
            ready: zig_ver.is_some(),
            version: zig_ver.clone().unwrap_or_else(|| "not installed".into()),
            note: if zig_ver.is_some() {
                "Freestanding zig build-exe -target wasm32-freestanding".into()
            } else {
                "Install zig on Control Plane host or upload compiled .wasm binary".into()
            },
        },
        ToolchainInfo {
            id: "assemblyscript",
            name: "TypeScript (AssemblyScript)",
            mode: "source",
            ready: asc_ver.is_some(),
            version: asc_ver.clone().unwrap_or_else(|| "not installed".into()),
            note: if asc_ver.is_some() {
                "AssemblyScript asc --optimize".into()
            } else {
                "Install assemblyscript (npm i -g assemblyscript) or upload compiled .wasm".into()
            },
        },
        ToolchainInfo {
            id: "wasm_binary",
            name: "Pre-compiled .wasm (Any Language)",
            mode: "binary",
            ready: true,
            version: "Velda ABI v1".into(),
            note: "Upload any polyglot .wasm binary containing velda_meta custom section".into(),
        },
    ]
}

fn probe_cmd(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|s| s.trim().to_string())
}

fn probe_rust_wasm32() -> (bool, String) {
    let Some(ver) = probe_cmd("rustc", &["--version"]) else {
        return (false, "not installed".into());
    };
    let ok = Command::new("rustc")
        .args([
            "--print",
            "target-libdir",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
            Path::new(&p).exists()
        })
        .unwrap_or(false);
    (ok, ver)
}

pub fn compile_source_or_binary(
    language: &str,
    source: Option<&str>,
    wasm_base64: Option<&str>,
) -> CompileResult {
    let start = Instant::now();
    let lang = language.trim().to_ascii_lowercase();

    let raw_wasm = if lang == "wasm_binary" {
        let Some(b64) = wasm_base64 else {
            return err_result(&lang, "Missing wasm_base64 for wasm_binary mode", start);
        };
        match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
            Ok(bytes) => bytes,
            Err(e) => return err_result(&lang, &format!("Invalid base64 wasm_binary: {e}"), start),
        }
    } else {
        let Some(src) = source else {
            return err_result(&lang, "Missing source code", start);
        };
        if let Err(e) = check_static_source_guard(&lang, src) {
            return err_result(&lang, &e, start);
        }
        let meta = match parse_mandatory_directives(src) {
            Ok(m) => m,
            Err(e) => return err_result(&lang, &e, start),
        };
        let compiled = match lang.as_str() {
            "rust" => compile_rust(src, &meta),
            "wat" => compile_wat(src, &meta),
            "c" => compile_c(src, &meta),
            "zig" => compile_zig(src, &meta),
            "tinygo" | "assemblyscript" => Err(format!(
                "Compiler toolchain '{lang}' is not installed on this host; install it or upload a compiled .wasm binary"
            )),
            other => Err(format!("Unsupported custom plugin language '{other}'")),
        };
        match compiled {
            Ok(bytes) => bytes,
            Err(e) => return err_result(&lang, &e, start),
        }
    };

    let compile_ms = start.elapsed().as_millis() as u64;

    if let Err(e) = validate_wasm_binary(&raw_wasm) {
        return err_result(&lang, &e.to_string(), start);
    }

    let aot_start = Instant::now();
    let (meta, vldc) = match precompile_wasm_to_vldc(&raw_wasm) {
        Ok(pair) => pair,
        Err(e) => return err_result(&lang, &e.to_string(), start),
    };
    let aot_compile_ms = aot_start.elapsed().as_millis() as u64;

    let mut hasher = Sha256::new();
    hasher.update(&raw_wasm);
    let sha_bytes: [u8; 32] = hasher.finalize().into();
    let sha256 = hex_lower(&sha_bytes);

    let compressed = match zstd::bulk::compress(&raw_wasm, 6) {
        Ok(c) => c,
        Err(e) => return err_result(&lang, &format!("Zstd compression failed: {e}"), start),
    };

    let wasm_zstd_base64 = base64::engine::general_purpose::STANDARD.encode(&compressed);

    CompileResult {
        ok: true,
        language: lang,
        sha256: Some(sha256),
        meta: Some(meta),
        raw_size_bytes: raw_wasm.len(),
        compressed_size_bytes: compressed.len(),
        cwasm_size_bytes: vldc.len(),
        compile_ms,
        aot_compile_ms,
        wasm_zstd_base64: Some(wasm_zstd_base64),
        error: None,
    }
}

fn err_result(lang: &str, msg: &str, start: Instant) -> CompileResult {
    CompileResult {
        ok: false,
        language: lang.to_string(),
        sha256: None,
        meta: None,
        raw_size_bytes: 0,
        compressed_size_bytes: 0,
        cwasm_size_bytes: 0,
        compile_ms: start.elapsed().as_millis() as u64,
        aot_compile_ms: 0,
        wasm_zstd_base64: None,
        error: Some(msg.to_string()),
    }
}

fn hex_lower(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(64);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn clean_compiler_command(bin: &str, workdir: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.current_dir(workdir);
    cmd.env_clear();
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    if let Ok(rustup) = std::env::var("RUSTUP_HOME") {
        cmd.env("RUSTUP_HOME", rustup);
    }
    if let Ok(cargo) = std::env::var("CARGO_HOME") {
        cmd.env("CARGO_HOME", cargo);
    }
    cmd.env("GOPROXY", "off");
    cmd
}

fn compile_wat(source: &str, meta: &VeldaMeta) -> Result<Vec<u8>, String> {
    let raw = wat::parse_str(source).map_err(|e| format!("WAT syntax error: {e}"))?;
    embed_velda_meta_section(&raw, meta).map_err(|e| e.to_string())
}

fn compile_rust(user_source: &str, meta: &VeldaMeta) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir failed: {e}"))?;
    let src_path = dir.path().join("plugin.rs");
    let out_path = dir.path().join("plugin.wasm");

    let wrapped = generate_rust_wrapper(user_source, meta);
    std::fs::write(&src_path, wrapped).map_err(|e| format!("write plugin.rs failed: {e}"))?;

    let sysroot = probe_cmd("rustc", &["--print", "sysroot"]);
    let rustc_bin = sysroot
        .as_deref()
        .map(|sr| Path::new(sr).join("bin/rustc"))
        .filter(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "rustc".to_string());

    let mut cmd = clean_compiler_command(&rustc_bin, dir.path());
    if let Some(ref sr) = sysroot {
        cmd.args(["--sysroot", sr.as_str()]);
    }
    cmd.args([
        "--edition=2021",
        "--crate-type=cdylib",
        "--target=wasm32-unknown-unknown",
        "-C",
        "opt-level=3",
        "-C",
        "panic=abort",
        "-C",
        "lto=fat",
        "-o",
    ])
    .arg(&out_path)
    .arg(&src_path);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to launch rustc: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Rust compilation failed:\n{stderr}"));
    }

    let raw = std::fs::read(&out_path).map_err(|e| format!("read plugin.wasm failed: {e}"))?;
    embed_velda_meta_section(&raw, meta).map_err(|e| e.to_string())
}

fn compile_c(user_source: &str, meta: &VeldaMeta) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir failed: {e}"))?;
    let src_path = dir.path().join("plugin.c");
    let out_path = dir.path().join("plugin.wasm");

    let arena_len = meta.min_arena_bytes() + 4096;
    let wrapped = format!(
        r#"#include <stdint.h>
#include <stddef.h>
static uint8_t VELDA_ARENA[{arena_len}];
__attribute__((export_name("velda_arena_ptr"))) uint32_t velda_arena_ptr(void) {{ return (uint32_t)(uintptr_t)VELDA_ARENA; }}
__attribute__((export_name("velda_arena_len"))) uint32_t velda_arena_len(void) {{ return {arena_len}u; }}
{user_source}
"#
    );
    std::fs::write(&src_path, wrapped).map_err(|e| format!("write plugin.c failed: {e}"))?;

    let mut cmd = clean_compiler_command("clang", dir.path());
    cmd.args([
        "--target=wasm32",
        "-O3",
        "-nostdlib",
        "-Wl,--no-entry",
        "-Wl,--export-dynamic",
        "-o",
    ])
    .arg(&out_path)
    .arg(&src_path);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to launch clang: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("C compilation failed:\n{stderr}"));
    }

    let raw = std::fs::read(&out_path).map_err(|e| format!("read plugin.wasm failed: {e}"))?;
    embed_velda_meta_section(&raw, meta).map_err(|e| e.to_string())
}

fn compile_zig(user_source: &str, meta: &VeldaMeta) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir failed: {e}"))?;
    let src_path = dir.path().join("plugin.zig");
    let out_path = dir.path().join("plugin.wasm");
    let arena_len = meta.min_arena_bytes() + 4096;
    let wrapped = format!(
        r#"var VELDA_ARENA: [{arena_len}]u8 = undefined;
export fn velda_arena_ptr() u32 {{ return @intFromPtr(&VELDA_ARENA); }}
export fn velda_arena_len() u32 {{ return {arena_len}; }}
{user_source}
"#
    );
    std::fs::write(&src_path, wrapped).map_err(|e| format!("write plugin.zig failed: {e}"))?;

    let mut cmd = clean_compiler_command("zig", dir.path());
    cmd.args([
        "build-exe",
        "-target",
        "wasm32-freestanding",
        "-O",
        "ReleaseFast",
        "-fno-entry",
        "-rdynamic",
    ])
    .arg(format!("-femit-bin={}", out_path.display()))
    .arg(&src_path);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to launch zig: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Zig compilation failed:\n{stderr}"));
    }

    let raw = std::fs::read(&out_path).map_err(|e| format!("read plugin.wasm failed: {e}"))?;
    embed_velda_meta_section(&raw, meta).map_err(|e| e.to_string())
}

fn generate_rust_wrapper(user_source: &str, meta: &VeldaMeta) -> String {
    let arena_len = meta.min_arena_bytes() + 4096;

    let (hdr_type, hdr_init) = match meta.header_mode {
        HeaderMode::None => ("HeaderNone", "HeaderNone"),
        HeaderMode::Ref => ("HeaderRef", "HeaderRef"),
        HeaderMode::RefMut => ("HeaderRefMut", "HeaderRefMut"),
        HeaderMode::Clone => ("HeaderClone<'a>", "HeaderClone::from_raw(hdr_ptr, hdr_len)"),
        HeaderMode::CloneMut => (
            "HeaderCloneMut<'a>",
            "HeaderCloneMut::from_raw(hdr_ptr, hdr_len, mut_writer)",
        ),
    };

    let (body_type, body_init) = match meta.body_mode {
        BodyMode::None => ("BodyNone", "BodyNone"),
        BodyMode::Clone => ("BodyClone<'a>", "BodyClone::from_raw(body_ptr, body_len)"),
        BodyMode::CloneMut => (
            "BodyCloneMut<'a>",
            "BodyCloneMut::from_raw(body_ptr, body_len, mut_writer)",
        ),
    };

    format!(
        r#"#![no_std]
#![allow(dead_code, unused_imports, unused_variables, unused_mut)]

#[panic_handler]
fn _velda_panic(_info: &core::panic::PanicInfo) -> ! {{
    core::arch::wasm32::unreachable()
}}

#[link(wasm_import_module = "velda")]
extern "C" {{
    fn header_get(name_ptr: u32, name_len: u32, out_ptr: u32, out_cap: u32) -> i32;
    fn header_set(name_ptr: u32, name_len: u32, val_ptr: u32, val_len: u32) -> i32;
    fn header_del(name_ptr: u32, name_len: u32) -> i32;
    fn param_get(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32;
    fn log(level: u32, msg_ptr: u32, msg_len: u32);
}}

#[repr(align(16))]
struct ArenaBuf([u8; {arena_len}]);
static mut VELDA_ARENA: ArenaBuf = ArenaBuf([0u8; {arena_len}]);

#[no_mangle]
pub extern "C" fn velda_arena_ptr() -> u32 {{
    unsafe {{ core::ptr::addr_of_mut!(VELDA_ARENA.0) as u32 }}
}}

#[no_mangle]
pub extern "C" fn velda_arena_len() -> u32 {{
    {arena_len}u32
}}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Phase {{
    PreRoute = 0,
    PreUpstream = 1,
    PostResponse = 2,
}}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Method(pub u8);

impl Method {{
    pub const GET: Self = Self(1);
    pub const POST: Self = Self(2);
    pub const PUT: Self = Self(3);
    pub const DELETE: Self = Self(4);
    pub const HEAD: Self = Self(5);
    pub const OPTIONS: Self = Self(6);
    pub const PATCH: Self = Self(7);
    pub const CONNECT: Self = Self(8);
    pub const TRACE: Self = Self(9);
    pub const PROPFIND: Self = Self(10);
    pub const PROPPATCH: Self = Self(11);
    pub const MKCOL: Self = Self(12);
    pub const COPY: Self = Self(13);
    pub const MOVE: Self = Self(14);
    pub const LOCK: Self = Self(15);
    pub const UNLOCK: Self = Self(16);
    pub const REPORT: Self = Self(17);
    pub const SEARCH: Self = Self(18);
    pub const MKCALENDAR: Self = Self(19);
    pub const BIND: Self = Self(20);
    pub const UNBIND: Self = Self(21);
    pub const REBIND: Self = Self(22);
    pub const ORDERPATCH: Self = Self(23);
    pub const PURGE: Self = Self(24);
}}

pub enum Action<'a> {{
    Continue,
    Respond {{ status: u16, body: &'a [u8] }},
    Reject {{ status: u16, message: &'a [u8] }},
}}

#[derive(Clone, Copy)]
pub struct MutLogWriter {{
    base: *mut u8,
    cap: usize,
    len_ptr: *mut u32,
}}

impl MutLogWriter {{
    #[inline]
    fn write_bytes(&self, bytes: &[u8]) -> bool {{
        unsafe {{
            let cur = *self.len_ptr as usize;
            if cur + bytes.len() > self.cap {{
                return false;
            }}
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(cur), bytes.len());
            *self.len_ptr = (cur + bytes.len()) as u32;
            true
        }}
    }}

    #[inline]
    pub fn push_header_set(&self, name: &str, value: &str) -> bool {{
        let nb = name.as_bytes();
        let vb = value.as_bytes();
        if nb.len() > u16::MAX as usize || vb.len() > u16::MAX as usize {{
            return false;
        }}
        let mut hdr = [0u8; 5];
        hdr[0] = 1;
        hdr[1..3].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        hdr[3..5].copy_from_slice(&(vb.len() as u16).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(nb) && self.write_bytes(vb)
    }}

    #[inline]
    pub fn push_header_del(&self, name: &str) -> bool {{
        let nb = name.as_bytes();
        if nb.len() > u16::MAX as usize {{
            return false;
        }}
        let mut hdr = [0u8; 3];
        hdr[0] = 2;
        hdr[1..3].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(nb)
    }}

    #[inline]
    pub fn push_body_set(&self, body: &[u8]) -> bool {{
        let mut hdr = [0u8; 5];
        hdr[0] = 3;
        hdr[1..5].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(body)
    }}

    #[inline]
    pub fn push_respond(&self, status: u16, body: &[u8]) -> bool {{
        let mut hdr = [0u8; 7];
        hdr[0] = 4;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        hdr[3..7].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(body)
    }}

    #[inline]
    pub fn push_reject(&self, status: u16, msg: &[u8]) -> bool {{
        let mlen = msg.len().min(u16::MAX as usize);
        let mut hdr = [0u8; 5];
        hdr[0] = 5;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        hdr[3..5].copy_from_slice(&(mlen as u16).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(&msg[..mlen])
    }}

    #[inline]
    pub fn push_set_status(&self, status: u16) -> bool {{
        let mut hdr = [0u8; 3];
        hdr[0] = 6;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        self.write_bytes(&hdr)
    }}
}}

#[inline]
fn velda_tag7(name: &[u8]) -> u8 {{
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < name.len() {{
        let b = name[i];
        let lower = if b >= b'A' && b <= b'Z' {{ b + 32 }} else {{ b }};
        hash ^= lower as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }}
    let masked = hash & ((1u64 << 63) - 1);
    let h = if masked == 0 {{ 1 }} else {{ masked }};
    let folded = ((h ^ (h >> 8) ^ (h >> 16) ^ (h >> 24)) as u8) & 0x7F;
    if folded == 0 {{ 1 }} else {{ folded }}
}}

#[inline]
fn eq_ignore_ascii_case(a: &[u8], b: &[u8]) -> bool {{
    if a.len() != b.len() {{
        return false;
    }}
    let mut i = 0;
    while i < a.len() {{
        if a[i].to_ascii_lowercase() != b[i].to_ascii_lowercase() {{
            return false;
        }}
        i += 1;
    }}
    true
}}

pub struct HeaderNone;

pub struct HeaderRef;
impl HeaderRef {{
    #[inline]
    pub fn get<'b>(&self, name: &str, buf: &'b mut [u8]) -> Option<&'b [u8]> {{
        let n = unsafe {{
            header_get(
                name.as_ptr() as u32,
                name.len() as u32,
                buf.as_mut_ptr() as u32,
                buf.len() as u32,
            )
        }};
        if n >= 0 {{ Some(&buf[..n as usize]) }} else {{ None }}
    }}
}}

pub struct HeaderRefMut;
impl HeaderRefMut {{
    #[inline]
    pub fn get<'b>(&self, name: &str, buf: &'b mut [u8]) -> Option<&'b [u8]> {{
        let n = unsafe {{
            header_get(
                name.as_ptr() as u32,
                name.len() as u32,
                buf.as_mut_ptr() as u32,
                buf.len() as u32,
            )
        }};
        if n >= 0 {{ Some(&buf[..n as usize]) }} else {{ None }}
    }}

    #[inline]
    pub fn set(&mut self, name: &str, value: &str) -> bool {{
        unsafe {{
            header_set(
                name.as_ptr() as u32,
                name.len() as u32,
                value.as_ptr() as u32,
                value.len() as u32,
            ) == 0
        }}
    }}

    #[inline]
    pub fn del(&mut self, name: &str) -> bool {{
        unsafe {{ header_del(name.as_ptr() as u32, name.len() as u32) == 0 }}
    }}
}}

pub struct HeaderClone<'a> {{
    raw: &'a [u8],
    count: usize,
    entries_off: usize,
}}

impl<'a> HeaderClone<'a> {{
    fn from_raw(ptr: u32, len: u32) -> Self {{
        if ptr == 0 || len < 8 {{
            return Self {{ raw: &[], count: 0, entries_off: 0 }};
        }}
        let raw = unsafe {{ core::slice::from_raw_parts(ptr as *const u8, len as usize) }};
        let count = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
        let tags_aligned = (count + 3) & !3;
        Self {{ raw, count, entries_off: 8 + tags_aligned }}
    }}

    #[inline]
    pub fn len(&self) -> usize {{
        self.count
    }}

    #[inline]
    pub fn get(&self, name: &str) -> Option<&'a [u8]> {{
        let target_tag = velda_tag7(name.as_bytes());
        let nb = name.as_bytes();
        let tags = &self.raw[8..8 + self.count];
        let mut i = 0;
        while i < self.count {{
            if (tags[i] & 0x7F) == target_tag {{
                let e = self.entries_off + i * 12;
                let n_off = u32::from_le_bytes([self.raw[e], self.raw[e+1], self.raw[e+2], self.raw[e+3]]) as usize;
                let v_off = u32::from_le_bytes([self.raw[e+4], self.raw[e+5], self.raw[e+6], self.raw[e+7]]) as usize;
                let n_len = u16::from_le_bytes([self.raw[e+8], self.raw[e+9]]) as usize;
                let v_len = u16::from_le_bytes([self.raw[e+10], self.raw[e+11]]) as usize;
                if eq_ignore_ascii_case(&self.raw[n_off..n_off + n_len], nb) {{
                    return Some(&self.raw[v_off..v_off + v_len]);
                }}
            }}
            i += 1;
        }}
        None
    }}

    #[inline]
    pub fn get_str(&self, name: &str) -> Option<&'a str> {{
        self.get(name).and_then(|b| core::str::from_utf8(b).ok())
    }}
}}

pub struct HeaderCloneMut<'a> {{
    inner: HeaderClone<'a>,
    writer: MutLogWriter,
}}

impl<'a> HeaderCloneMut<'a> {{
    fn from_raw(ptr: u32, len: u32, writer: MutLogWriter) -> Self {{
        Self {{ inner: HeaderClone::from_raw(ptr, len), writer }}
    }}

    #[inline]
    pub fn len(&self) -> usize {{
        self.inner.len()
    }}

    #[inline]
    pub fn get(&self, name: &str) -> Option<&'a [u8]> {{
        self.inner.get(name)
    }}

    #[inline]
    pub fn get_str(&self, name: &str) -> Option<&'a str> {{
        self.inner.get_str(name)
    }}

    #[inline]
    pub fn set(&mut self, name: &str, value: &str) -> bool {{
        self.writer.push_header_set(name, value)
    }}

    #[inline]
    pub fn del(&mut self, name: &str) -> bool {{
        self.writer.push_header_del(name)
    }}
}}

pub struct BodyNone;

pub struct BodyClone<'a> {{
    bytes: &'a [u8],
}}

impl<'a> BodyClone<'a> {{
    fn from_raw(ptr: u32, len: u32) -> Self {{
        let bytes = if ptr == 0 || len == 0 {{
            &[]
        }} else {{
            unsafe {{ core::slice::from_raw_parts(ptr as *const u8, len as usize) }}
        }};
        Self {{ bytes }}
    }}

    #[inline]
    pub fn as_slice(&self) -> &'a [u8] {{ self.bytes }}
    #[inline]
    pub fn len(&self) -> usize {{ self.bytes.len() }}
    #[inline]
    pub fn is_empty(&self) -> bool {{ self.bytes.is_empty() }}
    #[inline]
    pub fn contains(&self, needle: &[u8]) -> bool {{
        if needle.is_empty() {{ return true; }}
        if needle.len() > self.bytes.len() {{ return false; }}
        let mut i = 0;
        while i + needle.len() <= self.bytes.len() {{
            if &self.bytes[i..i + needle.len()] == needle {{
                return true;
            }}
            i += 1;
        }}
        false
    }}
}}

pub struct BodyCloneMut<'a> {{
    inner: BodyClone<'a>,
    writer: MutLogWriter,
}}

impl<'a> BodyCloneMut<'a> {{
    fn from_raw(ptr: u32, len: u32, writer: MutLogWriter) -> Self {{
        Self {{ inner: BodyClone::from_raw(ptr, len), writer }}
    }}

    #[inline]
    pub fn as_slice(&self) -> &'a [u8] {{ self.inner.as_slice() }}
    #[inline]
    pub fn len(&self) -> usize {{ self.inner.len() }}
    #[inline]
    pub fn is_empty(&self) -> bool {{ self.inner.is_empty() }}
    #[inline]
    pub fn contains(&self, needle: &[u8]) -> bool {{ self.inner.contains(needle) }}
    #[inline]
    pub fn set(&mut self, new_body: &[u8]) -> bool {{
        self.writer.push_body_set(new_body)
    }}
}}

pub struct Context<'a> {{
    pub phase: Phase,
    pub method: Method,
    pub status: u16,
    pub path: &'a str,
    pub query: &'a str,
    pub client_ip: &'a str,
    pub headers: {hdr_type},
    pub body: {body_type},
    writer: MutLogWriter,
}}

impl<'a> Context<'a> {{
    #[inline]
    pub fn param<'b>(&self, key: &str, buf: &'b mut [u8]) -> Option<&'b str> {{
        let n = unsafe {{
            param_get(
                key.as_ptr() as u32,
                key.len() as u32,
                buf.as_mut_ptr() as u32,
                buf.len() as u32,
            )
        }};
        if n >= 0 {{
            core::str::from_utf8(&buf[..n as usize]).ok()
        }} else {{
            None
        }}
    }}

    #[inline]
    pub fn log(&self, msg: &str) {{
        unsafe {{ log(1, msg.as_ptr() as u32, msg.len() as u32) }}
    }}

    #[inline]
    pub fn set_status(&mut self, status: u16) -> bool {{
        self.writer.push_set_status(status)
    }}

    #[inline]
    pub fn respond_header(&mut self, name: &str, value: &str) -> bool {{
        self.writer.push_header_set(name, value)
    }}
}}

#[inline]
fn read_u32(ptr: *const u8, off: usize) -> u32 {{
    unsafe {{
        let p = ptr.add(off);
        u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
    }}
}}

#[inline]
fn read_str<'a>(ptr: u32, len: u32) -> &'a str {{
    if ptr == 0 || len == 0 {{
        return "";
    }}
    let slice = unsafe {{ core::slice::from_raw_parts(ptr as *const u8, len as usize) }};
    core::str::from_utf8(slice).unwrap_or("")
}}

#[no_mangle]
pub extern "C" fn velda_handle(ctx_ptr: u32) -> i32 {{
    let base = ctx_ptr as *mut u8;
    let phase_raw = read_u32(base, 0);
    let phase = match phase_raw {{
        0 => Phase::PreRoute,
        1 => Phase::PreUpstream,
        _ => Phase::PostResponse,
    }};
    let method = Method(read_u32(base, 4) as u8);
    let status = read_u32(base, 8) as u16;
    let path = read_str(read_u32(base, 12), read_u32(base, 16));
    let query = read_str(read_u32(base, 20), read_u32(base, 24));
    let client_ip = read_str(read_u32(base, 28), read_u32(base, 32));
    let hdr_ptr = read_u32(base, 36);
    let hdr_len = read_u32(base, 40);
    let body_ptr = read_u32(base, 44);
    let body_len = read_u32(base, 48);
    let mut_ptr = read_u32(base, 52) as *mut u8;
    let mut_cap = read_u32(base, 56) as usize;
    let mut_len_ptr = unsafe {{ base.add(60) as *mut u32 }};

    let mut_writer = MutLogWriter {{
        base: mut_ptr,
        cap: mut_cap,
        len_ptr: mut_len_ptr,
    }};

    let mut ctx: Context<'_> = Context {{
        phase,
        method,
        status,
        path,
        query,
        client_ip,
        headers: {hdr_init},
        body: {body_init},
        writer: mut_writer,
    }};

    match handle(&mut ctx) {{
        Action::Continue => 0,
        Action::Respond {{ status, body }} => {{
            ctx.writer.push_respond(status, body);
            1
        }}
        Action::Reject {{ status, message }} => {{
            ctx.writer.push_reject(status, message);
            2
        }}
    }}
}}

// --- User plugin code ---
{user_source}
"#
    )
}
