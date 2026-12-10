# `custom_container` (`custom/container`)

In-process, isolated **Velda Container** plugin compiled from `.wasm` to native CPU machine code on `velda-edge` (`velda-container`) and executed inside per-core `ArenaRegion` slots with cooperative `fuel-slice` preemption.

```text
  Git CI / Local Build  ──►  Control Plane (velda-cp, zero compiler / zero bwrap)
  ─────────────────────────────────────────────────────────────────────────────
  POST /api/v1/containers/artifacts (Upload / CI Push) or /import-release (HTTPS)
        ──► Embed 16B `velda_meta` (if needed) ──► velda-container validate ──► Zstd DB

  Data Plane Cold Sync (velda-sync)
  ─────────────────────────────────────────────────────────────────────────────
  Pull-on-Miss /api/v1/sync/artifacts/:sha256 ──► SHA-256 Verify
        ──► Persist `<storage>/artifacts/<sha256>.wasm`

  Data Plane Hot Path (velda-worker-{i}, 0 lock, 0 alloc per slot hit)
  ─────────────────────────────────────────────────────────────────────────────
  RoutePluginPlan (u8 index) ──► Per-Core Slot (inline fast-path or u64 heavy pool)
        ──► Differential Overwrite (Header Table + Body) + Read-Only Sealed `env`
        ──► Native x86-64 / VM `velda_handle(ctx_ptr)` (fuel-metered / fuel-sliced)
        ──► Apply MutLog / Action ──► Return Slot (or reset on trap)
```

---

## 1. What This Plugin Does

`custom_container` executes user-authored HTTP logic natively inside `velda-edge` worker cores without out-of-process RPC hops, GC pauses, or dynamic scripting interpreters:

- **Polyglot compilation**: Any language targeting `wasm32-unknown-unknown` (Rust, WAT, C/C++, Zig, TinyGo) compiles down to a single deterministic `.wasm` artifact stored Zstd-compressed in Control Plane `plugin_artifacts` by SHA-256.
- **Explicit data-access contract**: Every `.wasm` artifact carries a 16-byte `velda_meta` (`VLDM`) custom section declaring `header` and `body` modes (embedded in CI or via `velda.toml` / contract selector on upload).
- **Zero-syscall sandbox**: Default-deny import allowlist permits ONLY 3 host functions in the `"velda"` namespace (`header_get`, `header_set`, `header_del`). Logs and sealed `env` variables live directly in `ContainerArena` (zero hostcalls). All WASI `fd_*`, `sock_*`, threads, GC, and multi-memory features are rejected at compile/load time.
- **Deterministic bounds**: Fuel metering (`fuel_limit`) bounds CPU instructions; `FixedMemoryLimiter` forbids runtime `memory.grow`; oversized headers (`431`) or bodies (`413`) fail fast before invoking Wasm.

---

## 2. Where It Sits in Velda Edge

- **Phase (`custom`)**: Attachable to **any HTTP traffic phase** (`pre_route`, `pre_upstream`, `post_response`) in strict FIFO order on any HTTP route (HTTP/1.1, HTTP/2, HTTP/3), and/or attached to the node-level **`background`** phase (`run_in_background: true`).
- **Worker Placement (`task.rs` / `TaskPlan`)**:
  - `w_code = 0`.
  - **Hot-path only (`run_in_background: false`)**: `w_input` is ignored (`weight = 0`), classified as `TaskKind::Dynamic` on `TaskPlane::Frontline`. Runs inline inside the request task on `velda-worker-{i}` with per-core `thread_local!` hot slots pre-warmed at boot.
  - **Background attached (`run_in_background: true`)**: `effective_weight = 0 + 0 + w_input` (must be `1..=100`), classified as `TaskKind::Dynamic` on `TaskPlane::Shadow`.
- **Protocol Restriction**: Strictly HTTP family (`SupportedProtocols::ALL_HTTP`). Rejected on gRPC and raw L4 routes.

---

## 3. Requirements & Prerequisites

- A pre-compiled `.wasm` artifact containing a valid `velda_meta` (`VLDM`) custom section uploaded via `POST /api/v1/containers/artifacts` (UI upload or Git CI push) or pulled via `POST /api/v1/containers/import-release`, producing a 64-character lowercase hex `artifact_sha256`.
- `velda-sync` configured to pull missing artifacts from `GET /api/v1/sync/artifacts/:sha256` and write `<storage>/artifacts/<sha256>.wasm`.
- **100% Explicit Config**: Every field in `CustomContainerConfig` is mandatory (`#[serde(deny_unknown_fields)]`, zero `#[serde(default)]`).

---

## 4. Quick Start Configuration

```json
{
  "id": "webdav-propfind-guard",
  "kind": "custom_container",
  "config": {
    "artifact_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "task_weight": 0,
    "run_in_background": false,
    "fuel_limit": 100000,
    "fail_mode": "fail_closed",
    "env": {
      "APP_ENV": "prod"
    },
    "warm_slots_per_core": 2
  }
}
```

---

## 5. Documentation Directory

- [RUNBOOK.md](RUNBOOK.md) — Complete parameter reference, mandatory `#velda.*` directives, operational recipes, and incident triage.
- [ARCHITECTURE.md](ARCHITECTURE.md) — Binary wire formats (`VLDM`, `VLDC`), linear memory arena layout, Flat 32-bit Header Table, differential overwrite, and sandbox proofs.
- [BENCHMARK.md](BENCHMARK.md) — Pinned-core `oha` throughput & p99 latency measurements across baseline, `ref_mut`, 4× chained Wasm calls, and WebDAV `PROPFIND+XML`.
- [TEST.md](TEST.md) — Verified `cargo test` & `go test` commands across `velda-container`, `velda-plugin`, and `control-plane/internal/container`.
