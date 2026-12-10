# `custom_container` — Deep Architecture

---

## 1. Binary Artifact Contracts (`VLDM` & `VLDC`)

### 1.1 `velda_meta` Custom Section (`VLDM`, 16 Bytes)
Embedded into every validated `.wasm` binary under custom section name `"velda_meta"` ([meta.rs](meta.rs)):

```text
Offset  Size  Field
──────  ────  ──────────────────────────────────────────────────────
0       4     Magic: b"VLDM"
4       1     abi_version (must == 1)
5       1     header_mode (0=None, 1=Ref, 2=RefMut, 3=Clone, 4=CloneMut)
6       1     body_mode   (0=None, 1=Clone, 2=CloneMut)
7       1     reserved    (must == 0)
8       4     header_max_bytes (u32 LE; 0 unless Clone/CloneMut, max 65_536)
12      4     body_max_bytes   (u32 LE; 0 unless Clone/CloneMut, max 10_485_760)
```

### 1.2 Precompiled Native `.cwasm` Envelope (`VLDC`, 20-Byte Header)
Produced by `velda-sync` via Wasmtime Cranelift (`OptLevel::Speed`, `consume_fuel(true)`, `wasm_gc(false)`, `wasm_multi_memory(false)`, `wasm_memory64(false)`) and persisted to `<storage>/artifacts/<sha256>.<arch>.cwasm` ([engine.rs](engine.rs)):

```text
[0..4]   b"VLDC"
[4..20]  16-byte VLDM VeldaMeta
[20..]   Wasmtime native Cranelift AOT machine code (deserialized zero-compile via Module::deserialize)
```

---

## 2. Sandbox & Memory Isolation Proofs

1. **Default-Deny Import Allowlist (`meta.rs`)**:
   - `validate_wasm_binary` parses the entire Wasm module with `wasmparser` before AOT compilation:
     - Enforces `wasm.len() <= 4 MiB` (`MAX_WASM_BINARY_BYTES`).
     - Rejects every import outside module `"velda"` and outside the 3 allowed hostcalls: `header_get`, `header_set`, `header_del`. Logs and sealed `env` variables are read/written directly through `ContainerArena` with zero hostcalls.
     - Forbids all WASI (`wasi_snapshot_preview1` / `wasi:*`), sockets, filesystems, and clocks.
     - Enforces single linear memory (`<= 256` pages = 16 MiB cap, `MAX_WASM_MEMORY_PAGES = 256`) and requires exports `memory`, `velda_arena_ptr`, `velda_arena_len`, `velda_handle`.
2. **Fixed Pre-Committed Linear Memory (`FixedMemoryLimiter`)**:
   - At warm-up (`prewarm_current_core()`), each slot instantiates the Wasm module, locks `FixedMemoryLimiter` so any runtime `memory.grow` immediately returns `Ok(false)` (trapping rather than calling `mmap` on the hot path), and performs **4 KiB stride first-touch writes** across the entire arena so OS minor page faults happen at boot, never on live traffic.
3. **Per-Core Lock-Free LIFO Hot Slots (`thread_local!`)**:
   - Each pinned `velda-worker-{i}` thread owns a `thread_local! RefCell<FxHashMap<u64, Vec<WasmSlot>>>`.
   - Acquisition pops the most recently used slot (maximizing L1d/L2 cache warmth) with **zero atomics and zero mutexes**.
   - On `OutOfFuel` or any Wasm trap, the dirty slot is **permanently discarded** (never returned to the pool), preventing corrupted linear-memory state from leaking to subsequent requests.

---

## 3. Linear Memory Arena Layout & Differential Overwrite

Every slot reserves a single contiguous guest arena `[arena_ptr .. arena_ptr + arena_len)`:

```text
+────────────────────────────────────────────────────────────────────────+
| [0 .. 64)        VeldaCtx Header (64B, 1 cache line)                   |
|                    phase, method, status, offsets/lengths for          |
|                    meta, header_table, body, mut_log                   |
+────────────────────────────────────────────────────────────────────────+
| [64 .. 4160)     Meta Scratch (4096 B): path, query, client_ip         |
+────────────────────────────────────────────────────────────────────────+
| [.. +hdr_max)    Flat 32-bit Header Table (Clone / CloneMut only)      |
|                    Reuses velda-core HeaderWorkspace::tags_raw()       |
|                    (7-bit precomputed tags, zero re-hashing!)          |
+────────────────────────────────────────────────────────────────────────+
| [.. +body_max)   Body Slab (Clone / CloneMut only)                     |
+────────────────────────────────────────────────────────────────────────+
| [.. arena_len)   MutLog Ring (>= 4096 B): host-applied opcodes         |
|                    OP_HEADER_SET(1), OP_HEADER_DEL(2), OP_BODY_SET(3), |
|                    OP_RESPOND(4), OP_REJECT(5), OP_SET_STATUS(6)       |
+────────────────────────────────────────────────────────────────────────+
```

### Cross-Request Confidentiality via Host Differential Overwrite
To prevent request `R_n` from ever reading residual tail bytes left by a larger previous request `R_{n-1}` without paying a full `memset(0, body_max)` on every request:
- Each `WasmSlot` tracks `prev_meta_len`, `prev_hdr_len`, and `prev_body_len`.
- When writing the current request's `curr_len` bytes into a region:
  - Copy `curr_len` bytes starting at offset `0`.
  - If `curr_len < prev_len`, zero **only the delta slice `[curr_len .. prev_len)`** (`O(max(curr, prev))` instead of `O(max_capacity)`).
  - Update `prev_len = curr_len`.
- Invariant: After host staging, every byte at offset `>= curr_len` that was ever touched by any prior request is guaranteed `0x00`, yielding zero cross-request information leakage ($I(R_{n-1}; R_n) = 0$) while preserving L1/L2 cache locality.

---

## 4. Static Source Guard (`velda-plugin-sim`)

Before invoking `rustc` / C / Go compilers inside a stripped `env -i` environment, `velda-plugin-sim` scans submitted source code and rejects compile-time host-file or environment exfiltration primitives (`include_bytes!`, `include_str!`, `env!`, `option_env!`, `#include "/..."`, `#embed`, `//go:embed`).
