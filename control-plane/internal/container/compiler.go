package container

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
)

const (
	veldaMetaSection    = "velda_meta"
	veldaABIVersion     = 1
	maxHeaderCloneBytes = 65536
	maxBodyCloneBytes   = 10485760

	defaultRodataBytes = 256 * 1024
	defaultStackBytes  = 64 * 1024
	defaultHeapBytes   = 1024 * 1024
	defaultLogBytes    = 4 * 1024
	defaultCallDepth   = 64
	defaultFuelLimit   = 100000
	defaultCodeBytes   = 1024 * 1024
)

type ContainerLimits struct {
	MaxRodataBytes uint32 `json:"max_rodata_bytes"`
	MaxStackBytes  uint32 `json:"max_stack_bytes"`
	MaxHeapBytes   uint32 `json:"max_heap_bytes"`
	MaxLogBytes    uint32 `json:"max_log_bytes"`
	MaxCallDepth   uint16 `json:"max_call_depth"`
	MaxFuel        uint64 `json:"max_fuel"`
	MaxCodeBytes   uint32 `json:"max_code_bytes"`
}

func defaultContainerLimits() ContainerLimits {
	return ContainerLimits{
		MaxRodataBytes: defaultRodataBytes,
		MaxStackBytes:  defaultStackBytes,
		MaxHeapBytes:   defaultHeapBytes,
		MaxLogBytes:    defaultLogBytes,
		MaxCallDepth:   defaultCallDepth,
		MaxFuel:        defaultFuelLimit,
		MaxCodeBytes:   defaultCodeBytes,
	}
}

func normalizeContainerLimits(in *ContainerLimits) ContainerLimits {
	d := defaultContainerLimits()
	if in == nil {
		return d
	}
	if in.MaxRodataBytes != 0 {
		d.MaxRodataBytes = in.MaxRodataBytes
	}
	if in.MaxStackBytes != 0 {
		d.MaxStackBytes = in.MaxStackBytes
	}
	if in.MaxHeapBytes != 0 {
		d.MaxHeapBytes = in.MaxHeapBytes
	}
	d.MaxLogBytes = in.MaxLogBytes
	if in.MaxCallDepth != 0 {
		d.MaxCallDepth = in.MaxCallDepth
	}
	if in.MaxFuel != 0 {
		d.MaxFuel = in.MaxFuel
	}
	if in.MaxCodeBytes != 0 {
		d.MaxCodeBytes = in.MaxCodeBytes
	}
	return d
}

type ToolchainInfo struct {
	ID      string `json:"id"`
	Name    string `json:"name"`
	Mode    string `json:"mode"`
	Ready   bool   `json:"ready"`
	Version string `json:"version"`
	Note    string `json:"note"`
}

func probeCmdLine(bin string, args ...string) (string, bool) {
	out, err := exec.Command(bin, args...).Output()
	if err != nil {
		return "", false
	}
	first := strings.SplitN(strings.TrimSpace(string(out)), "\n", 2)[0]
	return strings.TrimSpace(first), true
}

func probeRustWasm32() (bool, string) {
	ver, ok := probeCmdLine("rustc", "--version")
	if !ok {
		return false, "not installed"
	}
	out, err := exec.Command("rustc", "--print", "target-libdir", "--target", "wasm32-unknown-unknown").Output()
	if err != nil {
		return false, ver
	}
	p := strings.TrimSpace(string(out))
	if st, err := os.Stat(p); err != nil || !st.IsDir() {
		return false, ver
	}
	return true, ver
}

func probeToolchains() []ToolchainInfo {
	rustReady, rustVer := probeRustWasm32()
	watVer, watOK := probeCmdLine("wat2wasm", "--version")
	clangVer, clangOK := probeCmdLine("clang", "--version")
	tinygoVer, tinygoOK := probeCmdLine("tinygo", "version")
	zigVer, zigOK := probeCmdLine("zig", "version")
	ascVer, ascOK := probeCmdLine("asc", "--version")

	orNotInstalled := func(ok bool, ver string) string {
		if ok {
			return ver
		}
		return "not installed"
	}

	return []ToolchainInfo{
		{
			ID: "rust", Name: "Rust (wasm32-unknown-unknown)", Mode: "source",
			Ready: rustReady, Version: rustVer,
			Note: func() string {
				if rustReady {
					return "Freestanding Rust wasm32 compiled on Control Plane; Data Plane emits native machine code via velda-container"
				}
				return "Install target: rustup target add wasm32-unknown-unknown"
			}(),
		},
		{
			ID: "wat", Name: "WebAssembly Text (WAT)", Mode: "source",
			Ready: watOK, Version: orNotInstalled(watOK, watVer),
			Note: func() string {
				if watOK {
					return "wat2wasm assembler with mandatory #velda.* directive & velda_meta injection"
				}
				return "Install wabt (wat2wasm) on Control Plane host or upload compiled .wasm binary"
			}(),
		},
		{
			ID: "c", Name: "C (Clang wasm32)", Mode: "source",
			Ready: clangOK, Version: orNotInstalled(clangOK, clangVer),
			Note: func() string {
				if clangOK {
					return "Freestanding clang --target=wasm32 -O3 -nostdlib"
				}
				return "Install clang + lld on Control Plane host to enable inline C compilation"
			}(),
		},
		{
			ID: "zig", Name: "Zig (wasm32-freestanding)", Mode: "source",
			Ready: zigOK, Version: orNotInstalled(zigOK, zigVer),
			Note: func() string {
				if zigOK {
					return "Freestanding zig build-exe -target wasm32-freestanding"
				}
				return "Install zig on Control Plane host or upload compiled .wasm binary"
			}(),
		},
		{
			ID: "tinygo", Name: "Go (TinyGo wasm-unknown)", Mode: "source",
			Ready: tinygoOK, Version: orNotInstalled(tinygoOK, tinygoVer),
			Note: "Install tinygo on Control Plane host or upload compiled .wasm binary",
		},
		{
			ID: "assemblyscript", Name: "TypeScript (AssemblyScript)", Mode: "source",
			Ready: ascOK, Version: orNotInstalled(ascOK, ascVer),
			Note: "Install assemblyscript or upload compiled .wasm binary",
		},
		{
			ID: "wasm_binary", Name: "Pre-compiled .wasm (Any Language)", Mode: "binary",
			Ready: true, Version: "Velda Container ABI v1",
			Note: "Upload any polyglot .wasm binary containing velda_meta custom section",
		},
	}
}

type parsedVeldaMeta struct {
	headerMode     uint8
	bodyMode       uint8
	headerMaxBytes uint32
	bodyMaxBytes   uint32
}

func (m parsedVeldaMeta) minArenaBytes() uint32 {
	mutLog := uint32(4096)
	if m.headerMode == 4 {
		mutLog += m.headerMaxBytes
	}
	if m.bodyMode == 2 {
		mutLog += m.bodyMaxBytes
	}
	return 80 + 4096 + m.headerMaxBytes + m.bodyMaxBytes + mutLog
}

func parseStrictBytes(raw, label string, max uint32, lineNo int) (uint32, error) {
	clean := strings.ReplaceAll(strings.TrimSpace(raw), "_", "")
	if clean == "" {
		return 0, fmt.Errorf("line %d: #velda.%s(...) requires a pure positive integer in bytes, got %q", lineNo, label, raw)
	}
	for i := 0; i < len(clean); i++ {
		if clean[i] < '0' || clean[i] > '9' {
			return 0, fmt.Errorf("line %d: #velda.%s(...) requires a pure positive integer in bytes, got %q", lineNo, label, raw)
		}
	}
	v, err := strconv.ParseUint(clean, 10, 32)
	if err != nil || v == 0 || uint32(v) > max {
		return 0, fmt.Errorf("line %d: #velda.%s(%s) out of bounds (1..=%d bytes)", lineNo, label, raw, max)
	}
	return uint32(v), nil
}

func parseMandatoryDirectives(source string) (parsedVeldaMeta, error) {
	var hasHeader, hasBody bool
	var out parsedVeldaMeta
	lines := strings.Split(source, "\n")

	for idx, rawLine := range lines {
		trimmed := strings.TrimSpace(rawLine)
		if trimmed == "" {
			continue
		}
		var commentBody string
		switch {
		case strings.HasPrefix(trimmed, "//"):
			commentBody = strings.TrimSpace(trimmed[2:])
		case strings.HasPrefix(trimmed, ";;"):
			commentBody = strings.TrimSpace(trimmed[2:])
		case strings.HasPrefix(trimmed, "#velda."):
			commentBody = trimmed
		case strings.HasPrefix(trimmed, "#"):
			commentBody = strings.TrimSpace(trimmed[1:])
		default:
			goto done
		}

		var directive string
		switch {
		case strings.HasPrefix(commentBody, "#velda."):
			directive = commentBody[len("#velda."):]
		case strings.HasPrefix(commentBody, "@velda."):
			directive = commentBody[len("@velda."):]
		default:
			continue
		}

		lineNo := idx + 1
		switch {
		case strings.HasPrefix(directive, "header."):
			if hasHeader {
				return out, fmt.Errorf("line %d: duplicate #velda.header.* directive", lineNo)
			}
			spec := strings.TrimSpace(directive[len("header."):])
			switch {
			case spec == "none()":
				out.headerMode = 0
			case spec == "ref()":
				out.headerMode = 1
			case spec == "ref_mut()":
				out.headerMode = 2
			case strings.HasPrefix(spec, "clone(") && strings.HasSuffix(spec, ")"):
				n, err := parseStrictBytes(spec[6:len(spec)-1], "header.clone", maxHeaderCloneBytes, lineNo)
				if err != nil {
					return out, err
				}
				out.headerMode, out.headerMaxBytes = 3, n
			case strings.HasPrefix(spec, "clone_mut(") && strings.HasSuffix(spec, ")"):
				n, err := parseStrictBytes(spec[10:len(spec)-1], "header.clone_mut", maxHeaderCloneBytes, lineNo)
				if err != nil {
					return out, err
				}
				out.headerMode, out.headerMaxBytes = 4, n
			default:
				return out, fmt.Errorf("line %d: invalid #velda.header.%s", lineNo, spec)
			}
			hasHeader = true

		case strings.HasPrefix(directive, "body."):
			if hasBody {
				return out, fmt.Errorf("line %d: duplicate #velda.body.* directive", lineNo)
			}
			spec := strings.TrimSpace(directive[len("body."):])
			switch {
			case spec == "none()":
				out.bodyMode = 0
			case strings.HasPrefix(spec, "clone(") && strings.HasSuffix(spec, ")"):
				n, err := parseStrictBytes(spec[6:len(spec)-1], "body.clone", maxBodyCloneBytes, lineNo)
				if err != nil {
					return out, err
				}
				out.bodyMode, out.bodyMaxBytes = 1, n
			case strings.HasPrefix(spec, "clone_mut(") && strings.HasSuffix(spec, ")"):
				n, err := parseStrictBytes(spec[10:len(spec)-1], "body.clone_mut", maxBodyCloneBytes, lineNo)
				if err != nil {
					return out, err
				}
				out.bodyMode, out.bodyMaxBytes = 2, n
			default:
				return out, fmt.Errorf("line %d: invalid #velda.body.%s", lineNo, spec)
			}
			hasBody = true

		case strings.HasPrefix(directive, "phase"):
			return out, fmt.Errorf("line %d: #velda.phase(...) is forbidden — phase placement is controlled by Route config", lineNo)
		default:
			return out, fmt.Errorf("line %d: unknown Velda directive '#velda.%s'", lineNo, directive)
		}
	}

done:
	if !hasHeader {
		return out, fmt.Errorf("missing mandatory #velda.header.* directive at top of file")
	}
	if !hasBody {
		return out, fmt.Errorf("missing mandatory #velda.body.* directive at top of file")
	}
	return out, nil
}

func checkStaticSourceGuard(language, source string) error {
	if len(source) > 512*1024 {
		return fmt.Errorf("source code exceeds 512 KiB limit")
	}
	type rule struct{ needle, reason string }
	var rules []rule
	switch language {
	case "rust":
		rules = []rule{
			{"include_bytes!", "compile-time filesystem read"},
			{"include_str!", "compile-time filesystem read"},
			{"include!", "compile-time filesystem include"},
			{"env!", "compile-time host env read"},
			{"option_env!", "compile-time host env read"},
			{"#[path", "arbitrary module path inclusion"},
			{"std::fs", "filesystem access"},
			{"std::net", "network socket access"},
			{"std::process", "process execution"},
			{"std::env", "host environment access"},
		}
	case "c":
		rules = []rule{
			{`#include "/`, "absolute filesystem include"},
			{"#include </", "absolute filesystem include"},
			{`#include "..`, "parent traversal include"},
			{"#include <..", "parent traversal include"},
			{"#embed", "compile-time binary file embed"},
			{"sys/socket.h", "socket header"},
			{"fcntl.h", "file descriptor header"},
		}
	case "tinygo", "go":
		rules = []rule{
			{"//go:embed", "compile-time filesystem embed"},
			{"//go:cgo", "cgo native escape"},
			{`"os"`, "host OS package"},
			{`"net"`, "network socket package"},
			{`"syscall"`, "raw syscall package"},
		}
	case "zig":
		rules = []rule{
			{"@embedFile", "compile-time filesystem embed"},
			{"@cImport", "native C header import"},
			{"std.fs", "filesystem access"},
			{"std.net", "network socket access"},
		}
	}
	for i, line := range strings.Split(source, "\n") {
		for _, r := range rules {
			if strings.Contains(line, r.needle) {
				return fmt.Errorf("security guard rejected line %d: forbidden token %q (%s)", i+1, r.needle, r.reason)
			}
		}
	}
	return nil
}

func appendULEB128(buf *bytes.Buffer, val uint64) {
	for {
		b := byte(val & 0x7F)
		val >>= 7
		if val != 0 {
			b |= 0x80
		}
		buf.WriteByte(b)
		if val == 0 {
			return
		}
	}
}

func embedVeldaMetaSection(wasm []byte, meta parsedVeldaMeta) []byte {
	var encoded [16]byte
	copy(encoded[0:4], "VLDM")
	encoded[4] = veldaABIVersion
	encoded[5] = meta.headerMode
	encoded[6] = meta.bodyMode
	encoded[7] = 0
	binary.LittleEndian.PutUint32(encoded[8:12], meta.headerMaxBytes)
	binary.LittleEndian.PutUint32(encoded[12:16], meta.bodyMaxBytes)

	var body bytes.Buffer
	appendULEB128(&body, uint64(len(veldaMetaSection)))
	body.WriteString(veldaMetaSection)
	body.Write(encoded[:])

	var out bytes.Buffer
	out.Grow(len(wasm) + 6 + body.Len())
	out.Write(wasm)
	out.WriteByte(0x00)
	appendULEB128(&out, uint64(body.Len()))
	out.Write(body.Bytes())
	return out.Bytes()
}

func cleanCompilerCmd(bin, workdir string, args ...string) *exec.Cmd {
	cmd := exec.Command(bin, args...)
	cmd.Dir = workdir
	env := []string{"GOPROXY=off"}
	for _, k := range []string{"PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME"} {
		if v := os.Getenv(k); v != "" {
			env = append(env, k+"="+v)
		}
	}
	cmd.Env = env
	return cmd
}

func compileSourceToWasm(language, source string, limits ContainerLimits) ([]byte, error) {
	if err := checkStaticSourceGuard(language, source); err != nil {
		return nil, err
	}
	meta, err := parseMandatoryDirectives(source)
	if err != nil {
		return nil, err
	}

	switch language {
	case "rust":
		return compileRustToWasm(source, meta, limits)
	case "wat":
		return compileWatToWasm(source, meta)
	case "c":
		return compileCToWasm(source, meta, limits)
	case "zig":
		return compileZigToWasm(source, meta, limits)
	case "tinygo", "assemblyscript":
		return nil, fmt.Errorf("compiler toolchain %q is not installed on this host; install it or upload a compiled .wasm binary", language)
	default:
		return nil, fmt.Errorf("unsupported custom plugin language %q", language)
	}
}

func compileWatToWasm(source string, meta parsedVeldaMeta) ([]byte, error) {
	dir, err := os.MkdirTemp("", "velda-wat-*")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(dir)
	srcPath := filepath.Join(dir, "plugin.wat")
	outPath := filepath.Join(dir, "plugin.wasm")
	if err := os.WriteFile(srcPath, []byte(source), 0o600); err != nil {
		return nil, err
	}
	cmd := cleanCompilerCmd("wat2wasm", dir, srcPath, "-o", outPath)
	if out, err := cmd.CombinedOutput(); err != nil {
		return nil, fmt.Errorf("wat2wasm failed: %s", strings.TrimSpace(string(out)))
	}
	raw, err := os.ReadFile(outPath)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(raw, meta), nil
}

func compileRustToWasm(userSource string, meta parsedVeldaMeta, limits ContainerLimits) ([]byte, error) {
	dir, err := os.MkdirTemp("", "velda-rust-*")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(dir)
	srcPath := filepath.Join(dir, "plugin.rs")
	outPath := filepath.Join(dir, "plugin.wasm")

	wrapped := generateRustWrapper(userSource, meta)
	if err := os.WriteFile(srcPath, []byte(wrapped), 0o600); err != nil {
		return nil, err
	}

	sysroot, hasSysroot := probeCmdLine("rustc", "--print", "sysroot")
	rustcBin := "rustc"
	if hasSysroot {
		cand := filepath.Join(sysroot, "bin", "rustc")
		if _, err := os.Stat(cand); err == nil {
			rustcBin = cand
		}
	}
	args := []string{}
	if hasSysroot {
		args = append(args, "--sysroot", sysroot)
	}
	stackFlag := fmt.Sprintf("link-arg=-zstack-size=%d", limits.MaxStackBytes)
	args = append(args,
		"--edition=2021",
		"--crate-type=cdylib",
		"--target=wasm32-unknown-unknown",
		"-C", "opt-level=3",
		"-C", "panic=abort",
		"-C", "lto=fat",
		"-C", stackFlag,
		"-o", outPath,
		srcPath,
	)
	cmd := cleanCompilerCmd(rustcBin, dir, args...)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("Rust compilation failed:\n%s", strings.TrimSpace(stderr.String()))
	}
	raw, err := os.ReadFile(outPath)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(raw, meta), nil
}

func compileCToWasm(userSource string, meta parsedVeldaMeta, limits ContainerLimits) ([]byte, error) {
	dir, err := os.MkdirTemp("", "velda-c-*")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(dir)
	srcPath := filepath.Join(dir, "plugin.c")
	outPath := filepath.Join(dir, "plugin.wasm")

	arenaLen := meta.minArenaBytes() + 4096
	wrapped := fmt.Sprintf(`#include <stdint.h>
#include <stddef.h>
static uint8_t VELDA_ARENA[%d];
__attribute__((export_name("velda_arena_ptr"))) uint32_t velda_arena_ptr(void) { return (uint32_t)(uintptr_t)VELDA_ARENA; }
__attribute__((export_name("velda_arena_len"))) uint32_t velda_arena_len(void) { return %du; }
%s
`, arenaLen, arenaLen, userSource)
	if err := os.WriteFile(srcPath, []byte(wrapped), 0o600); err != nil {
		return nil, err
	}
	cmd := cleanCompilerCmd("clang", dir,
		"--target=wasm32",
		"-O3",
		"-nostdlib",
		"-Wl,--no-entry",
		"-Wl,--export-dynamic",
		fmt.Sprintf("-Wl,-z,stack-size=%d", limits.MaxStackBytes),
		"-o", outPath,
		srcPath,
	)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("C compilation failed:\n%s", strings.TrimSpace(stderr.String()))
	}
	raw, err := os.ReadFile(outPath)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(raw, meta), nil
}

func compileZigToWasm(userSource string, meta parsedVeldaMeta, limits ContainerLimits) ([]byte, error) {
	dir, err := os.MkdirTemp("", "velda-zig-*")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(dir)
	srcPath := filepath.Join(dir, "plugin.zig")
	outPath := filepath.Join(dir, "plugin.wasm")

	arenaLen := meta.minArenaBytes() + 4096
	wrapped := fmt.Sprintf(`var VELDA_ARENA: [%d]u8 = undefined;
export fn velda_arena_ptr() u32 { return @intFromPtr(&VELDA_ARENA); }
export fn velda_arena_len() u32 { return %d; }
%s
`, arenaLen, arenaLen, userSource)
	if err := os.WriteFile(srcPath, []byte(wrapped), 0o600); err != nil {
		return nil, err
	}
	cmd := cleanCompilerCmd("zig", dir,
		"build-exe",
		"-target", "wasm32-freestanding",
		"-O", "ReleaseFast",
		"-fno-entry",
		"-rdynamic",
		"--stack", fmt.Sprintf("%d", limits.MaxStackBytes),
		"-femit-bin="+outPath,
		srcPath,
	)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("Zig compilation failed:\n%s", strings.TrimSpace(stderr.String()))
	}
	raw, err := os.ReadFile(outPath)
	if err != nil {
		return nil, err
	}
	return embedVeldaMetaSection(raw, meta), nil
}

func generateRustWrapper(userSource string, meta parsedVeldaMeta) string {
	arenaLen := meta.minArenaBytes() + 4096
	hdrType, hdrInit := "HeaderNone", "HeaderNone"
	switch meta.headerMode {
	case 1:
		hdrType, hdrInit = "HeaderRef", "HeaderRef"
	case 2:
		hdrType, hdrInit = "HeaderRefMut", "HeaderRefMut"
	case 3:
		hdrType, hdrInit = "HeaderClone<'a>", "HeaderClone::from_raw(hdr_ptr, hdr_len)"
	case 4:
		hdrType, hdrInit = "HeaderCloneMut<'a>", "HeaderCloneMut::from_raw(hdr_ptr, hdr_len, mut_writer)"
	}

	bodyType, bodyInit := "BodyNone", "BodyNone"
	switch meta.bodyMode {
	case 1:
		bodyType, bodyInit = "BodyClone<'a>", "BodyClone::from_raw(body_ptr, body_len)"
	case 2:
		bodyType, bodyInit = "BodyCloneMut<'a>", "BodyCloneMut::from_raw(body_ptr, body_len, mut_writer)"
	}

	return fmt.Sprintf(`#![no_std]
#![allow(dead_code, unused_imports, unused_variables, unused_mut)]

#[panic_handler]
fn _velda_panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

#[link(wasm_import_module = "velda")]
extern "C" {
    fn header_get(name_ptr: u32, name_len: u32, out_ptr: u32, out_cap: u32) -> i32;
    fn header_set(name_ptr: u32, name_len: u32, val_ptr: u32, val_len: u32) -> i32;
    fn header_del(name_ptr: u32, name_len: u32) -> i32;
    fn param_get(key_ptr: u32, key_len: u32, out_ptr: u32, out_cap: u32) -> i32;
}

struct _VeldaStdioSink {
    base: *mut u8,
    cap: usize,
    len_ptr: *mut u32,
    flags_ptr: *mut u32,
}

static mut _VELDA_STDIO: _VeldaStdioSink = _VeldaStdioSink {
    base: core::ptr::null_mut(),
    cap: 0,
    len_ptr: core::ptr::null_mut(),
    flags_ptr: core::ptr::null_mut(),
};

impl _VeldaStdioSink {
    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        if self.cap == 0 || self.base.is_null() || self.len_ptr.is_null() {
            return;
        }
        unsafe {
            let cur = *self.len_ptr as usize;
            if cur >= self.cap {
                if !self.flags_ptr.is_null() {
                    *self.flags_ptr |= 1;
                }
                return;
            }
            let avail = self.cap - cur;
            let n = if bytes.len() <= avail {
                bytes.len()
            } else {
                if !self.flags_ptr.is_null() {
                    *self.flags_ptr |= 1;
                }
                avail
            };
            if n > 0 {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(cur), n);
                *self.len_ptr = (cur + n) as u32;
            }
        }
    }
}

impl core::fmt::Write for _VeldaStdioSink {
    #[inline]
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.write_bytes(s.as_bytes());
        Ok(())
    }
}

#[inline]
fn _velda_stdio_fmt(args: core::fmt::Arguments<'_>) {
    unsafe {
        let _ = core::fmt::Write::write_fmt(&mut *core::ptr::addr_of_mut!(_VELDA_STDIO), args);
    }
}

macro_rules! print {
    ($($arg:tt)*) => {{
        _velda_stdio_fmt(core::format_args!($($arg)*));
    }};
}

macro_rules! println {
    () => {{
        _velda_stdio_fmt(core::format_args!("\n"));
    }};
    ($($arg:tt)*) => {{
        _velda_stdio_fmt(core::format_args!($($arg)*));
        _velda_stdio_fmt(core::format_args!("\n"));
    }};
}

macro_rules! eprint {
    ($($arg:tt)*) => {{
        _velda_stdio_fmt(core::format_args!($($arg)*));
    }};
}

macro_rules! eprintln {
    () => {{
        _velda_stdio_fmt(core::format_args!("\n"));
    }};
    ($($arg:tt)*) => {{
        _velda_stdio_fmt(core::format_args!($($arg)*));
        _velda_stdio_fmt(core::format_args!("\n"));
    }};
}

#[repr(align(16))]
struct ArenaBuf([u8; %d]);
static mut VELDA_ARENA: ArenaBuf = ArenaBuf([0u8; %d]);

#[no_mangle]
pub extern "C" fn velda_arena_ptr() -> u32 {
    unsafe { core::ptr::addr_of_mut!(VELDA_ARENA.0) as u32 }
}

#[no_mangle]
pub extern "C" fn velda_arena_len() -> u32 {
    %du32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Phase {
    PreRoute = 0,
    PreUpstream = 1,
    PostResponse = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Method(pub u8);

impl Method {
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
}

pub enum Action<'a> {
    Continue,
    Respond { status: u16, body: &'a [u8] },
    Reject { status: u16, message: &'a [u8] },
}

#[derive(Clone, Copy)]
pub struct MutLogWriter {
    base: *mut u8,
    cap: usize,
    len_ptr: *mut u32,
}

impl MutLogWriter {
    #[inline]
    fn write_bytes(&self, bytes: &[u8]) -> bool {
        unsafe {
            let cur = *self.len_ptr as usize;
            if cur + bytes.len() > self.cap {
                return false;
            }
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(cur), bytes.len());
            *self.len_ptr = (cur + bytes.len()) as u32;
            true
        }
    }

    #[inline]
    pub fn push_header_set(&self, name: &str, value: &str) -> bool {
        let nb = name.as_bytes();
        let vb = value.as_bytes();
        if nb.len() > u16::MAX as usize || vb.len() > u16::MAX as usize {
            return false;
        }
        let mut hdr = [0u8; 5];
        hdr[0] = 1;
        hdr[1..3].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        hdr[3..5].copy_from_slice(&(vb.len() as u16).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(nb) && self.write_bytes(vb)
    }

    #[inline]
    pub fn push_header_del(&self, name: &str) -> bool {
        let nb = name.as_bytes();
        if nb.len() > u16::MAX as usize {
            return false;
        }
        let mut hdr = [0u8; 3];
        hdr[0] = 2;
        hdr[1..3].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(nb)
    }

    #[inline]
    pub fn push_body_set(&self, body: &[u8]) -> bool {
        let mut hdr = [0u8; 5];
        hdr[0] = 3;
        hdr[1..5].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(body)
    }

    #[inline]
    pub fn push_respond(&self, status: u16, body: &[u8]) -> bool {
        let mut hdr = [0u8; 7];
        hdr[0] = 4;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        hdr[3..7].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(body)
    }

    #[inline]
    pub fn push_reject(&self, status: u16, msg: &[u8]) -> bool {
        let mut hdr = [0u8; 7];
        hdr[0] = 5;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        hdr[3..7].copy_from_slice(&(msg.len() as u32).to_le_bytes());
        self.write_bytes(&hdr) && self.write_bytes(msg)
    }

    #[inline]
    pub fn push_set_status(&self, status: u16) -> bool {
        let mut hdr = [0u8; 3];
        hdr[0] = 6;
        hdr[1..3].copy_from_slice(&status.to_le_bytes());
        self.write_bytes(&hdr)
    }
}

#[inline]
fn velda_tag7(name: &[u8]) -> u8 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < name.len() {
        let b = name[i];
        let lower = if b >= b'A' && b <= b'Z' { b + 32 } else { b };
        hash ^= lower as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    let masked = hash & ((1u64 << 63) - 1);
    let h = if masked == 0 { 1 } else { masked };
    let folded = ((h ^ (h >> 8) ^ (h >> 16) ^ (h >> 24)) as u8) & 0x7F;
    if folded == 0 { 1 } else { folded }
}

#[inline]
fn eq_ignore_ascii_case(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i].to_ascii_lowercase() != b[i].to_ascii_lowercase() {
            return false;
        }
        i += 1;
    }
    true
}

pub struct HeaderNone;

pub struct HeaderRef;
impl HeaderRef {
    #[inline]
    pub fn get<'b>(&self, name: &str, buf: &'b mut [u8]) -> Option<&'b [u8]> {
        let n = unsafe {
            header_get(name.as_ptr() as u32, name.len() as u32, buf.as_mut_ptr() as u32, buf.len() as u32)
        };
        if n >= 0 { Some(&buf[..n as usize]) } else { None }
    }
}

pub struct HeaderRefMut;
impl HeaderRefMut {
    #[inline]
    pub fn get<'b>(&self, name: &str, buf: &'b mut [u8]) -> Option<&'b [u8]> {
        let n = unsafe {
            header_get(name.as_ptr() as u32, name.len() as u32, buf.as_mut_ptr() as u32, buf.len() as u32)
        };
        if n >= 0 { Some(&buf[..n as usize]) } else { None }
    }

    #[inline]
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        unsafe {
            header_set(name.as_ptr() as u32, name.len() as u32, value.as_ptr() as u32, value.len() as u32) == 0
        }
    }

    #[inline]
    pub fn del(&mut self, name: &str) -> bool {
        unsafe { header_del(name.as_ptr() as u32, name.len() as u32) == 0 }
    }
}

pub struct HeaderClone<'a> {
    raw: &'a [u8],
    count: usize,
    entries_off: usize,
}

impl<'a> HeaderClone<'a> {
    fn from_raw(ptr: u32, len: u32) -> Self {
        if ptr == 0 || len < 8 {
            return Self { raw: &[], count: 0, entries_off: 0 };
        }
        let raw = unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) };
        let count = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
        let tags_aligned = (count + 3) & !3;
        Self { raw, count, entries_off: 8 + tags_aligned }
    }

    #[inline]
    pub fn len(&self) -> usize { self.count }

    #[inline]
    pub fn get(&self, name: &str) -> Option<&'a [u8]> {
        let target_tag = velda_tag7(name.as_bytes());
        let nb = name.as_bytes();
        let tags = &self.raw[8..8 + self.count];
        let mut i = 0;
        while i < self.count {
            if (tags[i] & 0x7F) == target_tag {
                let e = self.entries_off + i * 12;
                let n_off = u32::from_le_bytes([self.raw[e], self.raw[e+1], self.raw[e+2], self.raw[e+3]]) as usize;
                let v_off = u32::from_le_bytes([self.raw[e+4], self.raw[e+5], self.raw[e+6], self.raw[e+7]]) as usize;
                let n_len = u16::from_le_bytes([self.raw[e+8], self.raw[e+9]]) as usize;
                let v_len = u16::from_le_bytes([self.raw[e+10], self.raw[e+11]]) as usize;
                if eq_ignore_ascii_case(&self.raw[n_off..n_off + n_len], nb) {
                    return Some(&self.raw[v_off..v_off + v_len]);
                }
            }
            i += 1;
        }
        None
    }

    #[inline]
    pub fn get_str(&self, name: &str) -> Option<&'a str> {
        self.get(name).and_then(|b| core::str::from_utf8(b).ok())
    }
}

pub struct HeaderCloneMut<'a> {
    inner: HeaderClone<'a>,
    writer: MutLogWriter,
}

impl<'a> HeaderCloneMut<'a> {
    fn from_raw(ptr: u32, len: u32, writer: MutLogWriter) -> Self {
        Self { inner: HeaderClone::from_raw(ptr, len), writer }
    }
    #[inline] pub fn len(&self) -> usize { self.inner.len() }
    #[inline] pub fn get(&self, name: &str) -> Option<&'a [u8]> { self.inner.get(name) }
    #[inline] pub fn get_str(&self, name: &str) -> Option<&'a str> { self.inner.get_str(name) }
    #[inline] pub fn set(&mut self, name: &str, value: &str) -> bool { self.writer.push_header_set(name, value) }
    #[inline] pub fn del(&mut self, name: &str) -> bool { self.writer.push_header_del(name) }
}

pub struct BodyNone;

pub struct BodyClone<'a> { bytes: &'a [u8] }
impl<'a> BodyClone<'a> {
    fn from_raw(ptr: u32, len: u32) -> Self {
        let bytes = if ptr == 0 || len == 0 { &[] } else { unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) } };
        Self { bytes }
    }
    #[inline] pub fn as_slice(&self) -> &'a [u8] { self.bytes }
    #[inline] pub fn len(&self) -> usize { self.bytes.len() }
    #[inline] pub fn is_empty(&self) -> bool { self.bytes.is_empty() }
    #[inline]
    pub fn contains(&self, needle: &[u8]) -> bool {
        if needle.is_empty() { return true; }
        if needle.len() > self.bytes.len() { return false; }
        let mut i = 0;
        while i + needle.len() <= self.bytes.len() {
            if &self.bytes[i..i + needle.len()] == needle { return true; }
            i += 1;
        }
        false
    }
}

pub struct BodyCloneMut<'a> { inner: BodyClone<'a>, writer: MutLogWriter }
impl<'a> BodyCloneMut<'a> {
    fn from_raw(ptr: u32, len: u32, writer: MutLogWriter) -> Self {
        Self { inner: BodyClone::from_raw(ptr, len), writer }
    }
    #[inline] pub fn as_slice(&self) -> &'a [u8] { self.inner.as_slice() }
    #[inline] pub fn len(&self) -> usize { self.inner.len() }
    #[inline] pub fn is_empty(&self) -> bool { self.inner.is_empty() }
    #[inline] pub fn contains(&self, needle: &[u8]) -> bool { self.inner.contains(needle) }
    #[inline] pub fn set(&mut self, new_body: &[u8]) -> bool { self.writer.push_body_set(new_body) }
}

pub struct Context<'a> {
    pub phase: Phase,
    pub method: Method,
    pub status: u16,
    pub path: &'a str,
    pub query: &'a str,
    pub client_ip: &'a str,
    pub headers: %s,
    pub body: %s,
    env_raw: &'a [u8],
    writer: MutLogWriter,
}

impl<'a> Context<'a> {
    #[inline]
    pub fn param<'b>(&self, key: &str, buf: &'b mut [u8]) -> Option<&'b str> {
        let n = unsafe {
            param_get(key.as_ptr() as u32, key.len() as u32, buf.as_mut_ptr() as u32, buf.len() as u32)
        };
        if n >= 0 { core::str::from_utf8(&buf[..n as usize]).ok() } else { None }
    }

    #[inline]
    fn lookup_baked(&self, key: &str, want_flag: u8) -> Option<&'a [u8]> {
        if self.env_raw.len() < 4 { return None; }
        let count = u32::from_le_bytes([self.env_raw[0], self.env_raw[1], self.env_raw[2], self.env_raw[3]]) as usize;
        let kb = key.as_bytes();
        let mut i = 0;
        while i < count {
            let e = 4 + i * 16;
            if e + 16 > self.env_raw.len() { break; }
            if self.env_raw[e] == want_flag {
                let n_len = u16::from_le_bytes([self.env_raw[e + 2], self.env_raw[e + 3]]) as usize;
                if n_len == kb.len() {
                    let v_len = u32::from_le_bytes([self.env_raw[e + 4], self.env_raw[e + 5], self.env_raw[e + 6], self.env_raw[e + 7]]) as usize;
                    let n_off = u32::from_le_bytes([self.env_raw[e + 8], self.env_raw[e + 9], self.env_raw[e + 10], self.env_raw[e + 11]]) as usize;
                    let v_off = u32::from_le_bytes([self.env_raw[e + 12], self.env_raw[e + 13], self.env_raw[e + 14], self.env_raw[e + 15]]) as usize;
                    if n_off + n_len <= self.env_raw.len()
                        && v_off + v_len <= self.env_raw.len()
                        && &self.env_raw[n_off..n_off + n_len] == kb
                    {
                        return Some(&self.env_raw[v_off..v_off + v_len]);
                    }
                }
            }
            i += 1;
        }
        None
    }

    #[inline] pub fn env_bytes(&self, name: &str) -> Option<&'a [u8]> { self.lookup_baked(name, 0) }
    #[inline] pub fn env(&self, name: &str) -> Option<&'a str> { self.env_bytes(name).and_then(|b| core::str::from_utf8(b).ok()) }
    #[inline] pub fn secret_bytes(&self, name: &str) -> Option<&'a [u8]> { self.lookup_baked(name, 1) }
    #[inline] pub fn secret(&self, name: &str) -> Option<&'a str> { self.secret_bytes(name).and_then(|b| core::str::from_utf8(b).ok()) }
    #[inline] pub fn set_status(&mut self, status: u16) -> bool { self.writer.push_set_status(status) }
    #[inline] pub fn respond_header(&mut self, name: &str, value: &str) -> bool { self.writer.push_header_set(name, value) }
}

#[inline]
fn read_u32(ptr: *const u8, off: usize) -> u32 {
    unsafe {
        let p = ptr.add(off);
        u32::from_le_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
    }
}

#[inline]
fn read_str<'a>(ptr: u32, len: u32) -> &'a str {
    if ptr == 0 || len == 0 { return ""; }
    let slice = unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) };
    core::str::from_utf8(slice).unwrap_or("")
}

#[no_mangle]
pub extern "C" fn velda_handle(ctx_ptr: u32) -> i32 {
    let base = ctx_ptr as *mut u8;
    let phase = match read_u32(base, 0) {
        0 => Phase::PreRoute,
        1 => Phase::PreUpstream,
        _ => Phase::PostResponse,
    };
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
    let mut_len_ptr = unsafe { base.add(60) as *mut u32 };
    let log_ptr = read_u32(base, 64) as *mut u8;
    let log_cap = read_u32(base, 68) as usize;
    let log_len_ptr = unsafe { base.add(72) as *mut u32 };
    let log_flags_ptr = unsafe { base.add(76) as *mut u32 };
    let env_ptr = read_u32(base, 80);
    let env_len = read_u32(base, 84);
    let env_raw: &[u8] = if env_ptr != 0 && env_len > 0 {
        unsafe { core::slice::from_raw_parts(env_ptr as *const u8, env_len as usize) }
    } else {
        &[]
    };
    unsafe {
        let sink = &mut *core::ptr::addr_of_mut!(_VELDA_STDIO);
        sink.base = log_ptr;
        sink.cap = log_cap;
        sink.len_ptr = log_len_ptr;
        sink.flags_ptr = log_flags_ptr;
    }

    let mut_writer = MutLogWriter { base: mut_ptr, cap: mut_cap, len_ptr: mut_len_ptr };
    let mut ctx: Context<'_> = Context {
        phase, method, status, path, query, client_ip,
        headers: %s,
        body: %s,
        env_raw,
        writer: mut_writer,
    };

    match handle(&mut ctx) {
        Action::Continue => 0,
        Action::Respond { status, body } => { ctx.writer.push_respond(status, body); 1 }
        Action::Reject { status, message } => { ctx.writer.push_reject(status, message); 2 }
    }
}

%s
`, arenaLen, arenaLen, arenaLen, hdrType, bodyType, hdrInit, bodyInit, userSource)
}
