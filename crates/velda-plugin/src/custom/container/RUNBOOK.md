# `custom_container` — Operations & Configuration Runbook

---

## 1. Configuration Philosophy (100% Explicit, Zero Fallback)

`CustomContainerConfig` enforces `#[serde(deny_unknown_fields)]` with **zero `#[serde(default)]`** attributes. Missing any field or passing unknown keys fails validation immediately at Control Plane save and `velda-sync` compilation.

---

## 2. Parameter Reference

| Field | Type | Required | Constraints | Description |
| :--- | :---: | :---: | :--- | :--- |
| `artifact_sha256` | `String` | Yes | Exactly 64 lowercase hex chars | Content-addressed SHA-256 of the raw `.wasm` binary stored in `plugin_artifacts`. |
| `task_weight` | `u8` | Yes | `0..=100` (UI default `0`) | Generic `custom` phase input weight (`w_input`). Ignored on hot-path-only routes; must be `1..=100` when `run_in_background: true`. |
| `run_in_background` | `bool` | Yes | `true` / `false` | Attaches the plugin to the gateway's node-level `background` phase (`Dynamic` task on `Shadow`). |
| `fuel_limit` | `u64` | Yes | `1_000..=50_000_000` | Maximum Wasmtime fuel units per invocation. Exhaustion traps immediately and permanently discards the dirty hot slot. |
| `fail_mode` | `enum` | Yes | `"fail_closed"` \| `"fail_open"` | Trap / fuel-exhaustion policy: `fail_closed` returns `500 Internal Server Error`; `fail_open` logs warning and returns `Action::Continue`. |
| `env` | `map<string, string>` | Yes | `<= 64` entries; key `1..=128` B; val `<= 8192` B | Unified end-to-end sealed environment variables baked into read-only `ContainerArena` RAM on cold load and readable via `ctx.env("KEY")` (0 hostcalls). |
| `warm_slots_per_core` | `u8` | Yes | `1..=8` | Number of pre-instantiated, pre-touched Wasm linear-memory slots pinned per Frontline core at startup. |

---

## 3. Mandatory Source Directives (`velda-plugin-sim`)

Every source file compiled through Studio or `velda-plugin-sim` MUST declare both directives in top-of-file comments (`//` or `;;`). There are **no silent defaults**, and `#velda.phase(...)` is explicitly forbidden (phase placement is strictly controlled by Route / Background config):

| Directive | Allowed Values | Effect on `PluginCapability` & Linear Memory |
| :--- | :--- | :--- |
| `#velda.header.*` | `none`, `ref`, `ref_mut`, `clone(M)`, `clone_mut(M)` | `M` in pure bytes (`1..=65_536`). `ref`/`ref_mut` access live `HeaderWorkspace` via hostcalls with zero header slab copy. `clone`/`clone_mut` serialize a Flat 32-bit Header Table into the slot's arena; headers exceeding `M` fail fast with HTTP `431`. |
| `#velda.body.*` | `none`, `clone(N)`, `clone_mut(N)` | `N` in pure bytes (`1..=10_485_760`). `none` keeps full zero-copy body passthrough. `clone`/`clone_mut` copy up to `N` bytes into the slot's pre-committed arena; payloads exceeding `N` fail fast with HTTP `413`. |

---

## 4. Scenario-Based Recipes

### Recipe A — Ultra-Low-Latency Header Guard (`ref_mut` + `body.none`)
Use for auth checks, method guards (`PURGE`), or header rewriting where the request body must stay zero-copy passthrough:
- Directives: `// #velda.header.ref_mut` and `// #velda.body.none`
- Config: `fuel_limit: 50000`, `fail_mode: "fail_closed"`, `warm_slots_per_core: 2`, `task_weight: 0`, `run_in_background: false`.

### Recipe B — Payload Inspector (WebDAV `PROPFIND` XML / JSON Guard)
Use when inspecting or transforming bounded bodies:
- Directives: `// #velda.header.clone_mut(16384)` and `// #velda.body.clone(65536)`
- Config: `fuel_limit: 250000`, `fail_mode: "fail_closed"`, `warm_slots_per_core: 2`, `task_weight: 0`, `run_in_background: false`.
- Declare exact upper bound `N` in bytes; bodies above `N` are rejected immediately with `413 Payload Too Large` before invoking Wasm.

---

## 5. Observability Signals

| Wire Status | Cause |
| :--- | :--- |
| `431 Request Header Fields Too Large` | Inbound headers exceed `VeldaMeta.header_max_bytes` in `clone` / `clone_mut` mode. |
| `413 Payload Too Large` | Inbound body exceeds `VeldaMeta.body_max_bytes` in `clone` / `clone_mut` mode. |
| `500 Internal Server Error` | Wasm trap, `OutOfFuel`, or invalid MutLog frame under `fail_mode: "fail_closed"`. |
| Plugin-defined status (`2xx`–`5xx`) | Guest returned `ACTION_RESPOND` (`1`) or `ACTION_REJECT` (`2`) via `OP_RESPOND` / `OP_REJECT`. |

---

## 6. Incident Triage Playbook

1. **Symptom**: Sync fails with `Failed to load .cwasm artifact` or `Invalid .cwasm artifact header`.
   - **Cause**: Missing artifact on disk or CPU architecture mismatch (`x86_64` vs `aarch64`).
   - **Resolution**: Verify `velda-sync` has access to `/api/v1/sync/artifacts/:sha256` and `VELDA_STORAGE_DIR/artifacts` is writable. Delete corrupt `.cwasm` and trigger a sync reconcile to re-AOT compile for the local host arch.
2. **Symptom**: Requests fail with `500` and logs show `OutOfFuel`.
   - **Cause**: Guest loop exceeded `fuel_limit` on large input.
   - **Resolution**: Test the payload in **Custom Wasm AOT Studio** simulator to inspect `fuel_used`, then tighten guest logic or raise `fuel_limit` (no Wasm recompilation required).
3. **Symptom**: Save rejected with `Background phase requires effective task_weight in 1..=100`.
   - **Cause**: `run_in_background: true` with `task_weight: 0` (since `custom_container` has `w_code = 0`).
   - **Resolution**: Set `task_weight` in `1..=100` or disable `run_in_background`.
