# Velda Edge — Serverless Wasm Container Examples

Runnable WebAssembly (`.wasm`) edge workers targeting **`velda-container`** (stateless per-request execution, MMU guard pages, zero-GC dirty-page arena resets, native x86-64 JIT with portable VM fallback on ARM64).

## Available Examples

| Example | Language | What It Demonstrates |
|---|---|---|
| [`hello-worker/`](hello-worker/) | Rust (`no_std`, `wasm32-unknown-unknown`) | Minimal starter (~956 B): embedding `velda_meta`, reading `path` and `x-user` via `velda::header_get`, emitting response headers (`OP_RESP_HEADER_SET`), and returning `200 OK` JSON (`OP_RESPOND`). |
| [`etp-session-guard/`](etp-session-guard/README.md) | Rust (`no_std`, `wasm32-unknown-unknown`) | Production edge auth & rate limiter (~8.4 KB): sealed `ctx.env`, `BakedEtpTable` lookup, 3-step fiber-yielding Valkey/Redis `velda::etp_call` (`GET` → `INCR` → `EXPIRE`), structured `log_buf` logs, and both `serverless` (`200`/`401`/`403`/`429`/`503`) and `middleware` (`ACTION_CONTINUE` + header diff) modes. |

---

## Quick Start: Build, Validate & Simulate Locally

### 1. Add the WebAssembly target (once)

```bash
rustup target add wasm32-unknown-unknown
```

### 2. Compile `hello-worker` to `.wasm`

```bash
cd example/container/hello-worker
cargo build --release --target wasm32-unknown-unknown
```

Output binary: `target/wasm32-unknown-unknown/release/hello_worker.wasm` (~956 bytes raw, ~671 bytes zstd).

### 3. Validate & Simulate with `velda-container`

From the repository root (or using `/usr/local/bin/velda-container` installed via `.deb`/`.rpm`):

```bash
WASM_B64="$(base64 -w0 example/container/hello-worker/target/wasm32-unknown-unknown/release/hello_worker.wasm)"

# Static validation + AOT JIT compile check
printf '{"wasm_base64":"%s","serverless":true}\n' "$WASM_B64" \
  | cargo run --release -p velda-container -- validate

# Simulate a live HTTP request + microbenchmark latency
printf '{"wasm_base64":"%s","serverless":true,"bench_iterations":100,"request":{"method":"GET","path":"/hello","headers":{"x-user":"velda"}}}\n' "$WASM_B64" \
  | cargo run --release -p velda-container -- simulate
```

### 4. Deploy via Web Console

1. Open the Velda Console (`http://127.0.0.1:8080`).
2. Go to **Containers → Create Container**, upload `hello_worker.wasm`, configure limits / sealed `ctx.env` / ETP allowlist, and test it directly in the built-in Simulator.
3. Attach the container as a target on an HTTP Route and merge the ChangeOps PR — `velda-sync` compiles and hot-reloads the worker onto every Edge core in `< 1 ms`.

---

## Velda Container ABI v1 Summary

| Contract | Requirement |
|---|---|
| Custom section | `velda_meta` (16 bytes: magic `VLDM`, ABI `1`, `header_mode`, `body_mode`, `0`, `header_max_bytes: u32`, `body_max_bytes: u32`) |
| Required exports | `memory`, `velda_arena_ptr() -> i32`, `velda_arena_len() -> i32`, `velda_handle(arena_ptr: i32) -> i32` |
| Host imports (`"velda"`) | `header_get(name_ptr, name_len, out_ptr, out_cap) -> i32`, `header_set(...) -> i32`, `header_del(...) -> i32`, `etp_call(binding_idx, req_ptr, req_len, out_ptr, out_cap) -> i32` |
| Return action | `0` = Continue, `1` = Respond (via `OP_RESPOND` in mutation log), `2` = Reject (`OP_REJECT`) |
| Offline ETP simulation | Pass `"etps": [{"id":"...","kind":"valkey"}]` and `"etp_mocks": [{"binding":"...","verb":"get","target":"...","status":"ok","body":"..."}]` to `velda-container simulate` (returns `etp_calls` and `etp_trace`). |
