# Authoring Plugins for Velda Edge

A step-by-step developer guide for designing, scheduling (**`task.rs` / `PluginTaskDescriptor`**), registering, and verifying plugins in the **Velda Edge Data Plane**.

---

## 1. Engineering Mindset & Non-Negotiables

Before writing code, review `AGENTS.md` and `.agent/rules/coding-style.md`:

1. **Flat Workflows (`AGENTS.md §2.2 & §2.3`)**:
   - Keep request evaluation linear and readable top-to-bottom within its workflow owner.
   - Prefer static dispatch (`enum`) and contiguous memory layouts (`Box<[T]>`, `u8` indices) over pointer-chasing graphs.
2. **Zero-IO Hot Path (`AGENTS.md §2.4`)**:
   - **NEVER** parse JSON config, perform disk I/O, or compile regexes/CIDRs/keys on the request hot path.
   - Pre-compile and pre-bake all static state (wire header slabs, HMAC keys, Wasm `.cwasm` AOT modules, arenas) inside `from_config` and `attach_etp`.
3. **Never Spawn Detached OS Threads or Tasks**:
   - **NEVER** call `std::thread::spawn` or `tokio::spawn` inside `from_config`.
   - Persistent background loops **MUST** go through `task_weight()` + `spawn_task()` / `spawn_task_with_weight()` so [`coordinator.rs`](src/coordinator.rs) reconciles them cleanly onto `Supervisor` or `Shadow` (`SCHED_IDLE`) and drains them on hot-reload.
4. **Strict Explicit Config (Fail-Fast)**:
   - Each plugin owns its `config.rs`, `validation.rs`, and `plugin.rs`. Reject incomplete or invalid configurations at compile/load time instead of silently falling back.
5. **Hard Arena & Phase Bounds**:
   - `MAX_GATEWAY_PLUGINS = 256` (dense `u8` index into [`PluginArena`](src/plan.rs)).
   - `MAX_PHASE_PLUGINS = 64` (`u8` indices per phase = 64 bytes = 1 L1d cache line).

---

## 2. Step 1: Separate Phase Placement from Task Scheduling

### Axis 1 — Choose the Plugin Phase (`plan.rs`)

| Phase | Owner Module | Directory | Primary Purpose |
| :--- | :--- | :--- | :--- |
| **`pre_route`** | [`src/pre_route/mod.rs`](src/pre_route/mod.rs) | `src/pre_route/` | IP filtering, WAF, CORS preflight, method/resource limits. Runs before upstream dispatch. |
| **`pre_upstream`** | [`src/pre_upstream/mod.rs`](src/pre_upstream/mod.rs) | `src/pre_upstream/` | Auth, rate limiting, metering, header/URL rewrite, canary/mirror target selection. |
| **`post_response`** | [`src/post_response/mod.rs`](src/post_response/mod.rs) | `src/post_response/` | Response headers, CORS, cache store, compression, LLM token quota. |
| **`background`** | [`src/background/mod.rs`](src/background/mod.rs) | `src/background/` | Node-global standalone daemons (`health_probe`, telemetry/log exporters). |
| **`custom`** | [`src/custom/mod.rs`](src/custom/mod.rs) | `src/custom/` | Multi-phase extensible plugins (`container`, `serverless_invoke`) attachable to any traffic phase and/or `background`, with mandatory generic `task_weight` (`0..=100`). |

### Axis 2 — Declare Your `PluginTaskDescriptor` (`task.rs`)

`task.rs` is **completely blind to plugin kinds**. Every plugin declares its own `code_weight` (`0..=100`) and static `TaskPlane` (`Frontline` / `Shadow` / `Supervisor`) inside its owning phase module's `task_descriptor(config)`:

- **Non-custom plugins (`is_custom = false`, `w_input = 0`)**:
  - `code_weight == 0` → `TaskKind::None` on `TaskPlane::Frontline`.
  - `code_weight ∈ 1..=100` → `TaskKind::Static` directly on the declared `TaskPlane` (`Supervisor` for `health_probe`, `Shadow` for exporters & ETP sync loops).
- **Custom plugins (`is_custom = true`, mandatory `task_weight` `w_input ∈ 0..=100`)**:
  - Attached to `background` (`run_in_background: true`): `weight = 0 + w_code + w_input` (must be `1..=100`) → `TaskKind::Dynamic` on `TaskPlane::Shadow`.
  - Attached to hot-path phases only (`run_in_background: false`): `w_input` is **not** added (`weight = 0 + w_code`) → `TaskKind::Dynamic` on `TaskPlane::Frontline` (if `w_code == 0`) or `TaskPlane::Shadow` (if `w_code > 0`, e.g., async FaaS drainer).
- **Per-Request One-Shot Offload**: For sporadic fire-and-forget work triggered by a request (`request_mirror`, `oauth2_introspection`), use [`try_dispatch_shadow`](src/hook.rs) onto the core-local Shadow lane.

---

## 3. Step 2: Implement Plugin & Phase Trait

Create a dedicated subfolder under the owning phase (`src/<phase>/<plugin_name>/{mod.rs, config.rs, validation.rs, plugin.rs}`). For multi-ETP plugins (such as `serverless_invoke` or exporters), add a `providers/` directory with one file per provider that pre-bakes wire slabs and crypto keys during `attach_etp()`.

Key trait methods every traffic plugin implements:
- `id(&self) -> &str`
- `on_request` / `on_upstream_request` (`try_on_upstream_request` + `on_upstream_request_async`) / `on_response`
- `capability(&self) -> PluginCapability`
- `supported_protocols(&self) -> SupportedProtocols`
- `task_weight(&self) -> u8` (returns the plugin's `w_code`, `0..=100`)
- `spawn_task(self: Arc<Self>, handle: &TaskHandle, shutdown: watch::Receiver<bool>) -> Option<JoinHandle<()>>` (use `crate::task::spawn_task` with `Task { name, task_weight, fut }` so `TaskWeightGuard` tracks lane load automatically)

---

## 4. Step 3: Register in Phase Module & Validation

1. **Register in your phase sub-dispatcher** (`src/<phase>/mod.rs`):
   - Add `pub mod <plugin_name>;`
   - Add `"<plugin_kind>"` to `owns_kind(kind)`
   - Add `"<plugin_kind>"` to `instantiate(...)`
   - Add `"<plugin_kind>"` to `task_descriptor(config)` if `w_code > 0` or `custom` / `background`.
2. **Wire dedicated validation in [`src/validation.rs`](src/validation.rs)**:
   - Add an explicit `"<plugin_kind>"` match arm calling your plugin's own validator (`validate_<plugin_name>_config`) and add `"<plugin_kind>"` to `canonical_protocol_family_for_kind`.
3. **Register in Control Plane & Console UI**:
   - Go CP: `control-plane/internal/plugin/{catalog.go, validate.go}` and `control-plane/internal/sync/compiler.go` (ETP allowlist & HTTP-only guard if applicable).
   - React UI: `ui/src/features/plugins/catalog/<phase>/<plugin_name>.tsx` and register in `catalog/index.ts`.

---

## 5. Step 4: Verification Commands

```bash
cargo fmt --check
cargo clippy -p velda-plugin -p velda-sync -p velda-edge --all-targets -- -D warnings
cargo test -p velda-plugin -p velda-sync -p velda-edge
```
