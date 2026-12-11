# `velda-plugin`

High-performance, protocol-bound, phase-differentiated Plugin Engine with **flattened `u8` Phase Placement** and **SRP Static/Dynamic Task Planning (`task.rs`)** for the **Velda Edge Data Plane**.

> [!NOTE]
> For a developer guide on authoring, registering, and testing plugins, see [AUTHORING_PLUGINS.md](AUTHORING_PLUGINS.md).

---

## 1. Architectural Philosophy & Invariants

Traditional API gateways rely on untyped property bags (`HashMap<String, Box<dyn Any>>`), runtime type downcasting, per-request JSON parsing, and ad-hoc background threads. In high-throughput edge systems, those patterns cause tail-latency jitter, allocator contention, and leaked tasks on reload.

`velda-plugin` enforces strict compile-time and runtime invariants:

1. **Two Orthogonal Axes — Phase Placement ≠ Task Dispatch**:
   - **Phase Placement ([`plan.rs`](src/plan.rs))**: Answers *when* a plugin executes (`pre_route`, `pre_upstream`, `post_response`, `background`). All gateway plugins live in a single contiguous `PluginArena` indexed by dense `u8` (`MAX_GATEWAY_PLUGINS = 256`). Each phase slice holds at most `MAX_PHASE_PLUGINS = 64` `u8` indices (**64 bytes = 1 L1d cache line**).
   - **Task Planning ([`task.rs`](src/task.rs))**: Answers *which worker plane* owns a plugin's task (`Frontline`, `Shadow`, `Supervisor`) and whether it is `Static` or `Dynamic`, compiled ahead of time into 4-byte `#[repr(C)]` `PluginTaskSpec` records inside `plugins.bin`.
2. **Protocol-Bound Plugins ([`SupportedProtocols`](src/capability.rs))**: Plugins declare supported protocols via compile-time bitflags (`HTTP1`, `HTTP2`, `HTTP3`, `GRPC`, `TCP`, `UDP`). Mismatches fail fast during config compilation, never on the hot path.
3. **Reverse Permission Granting ([`PluginCapability`](src/capability.rs))**: Plugins explicitly declare read/write access levels separately for headers and payloads (`None < Read < Write`).
4. **Zero-IO Hot Path**: `from_config(&PluginConfig)` compiles all state, regexes, CIDRs, AOT Wasm modules, pre-baked wire slabs, and HMAC keys into RAM ahead of time. Request hooks perform zero JSON config parsing and zero disk I/O.
5. **No Rogue Threads or Hidden Spawns**: Plugins **MUST NOT** spawn raw OS threads (`std::thread::spawn`) or detached `tokio::spawn` loops inside `from_config`. All managed background loops are reconciled deterministically by [`coordinator.rs`](src/coordinator.rs) from the compiled `TaskPlan`.

---

## 2. Phase Placement (`plan.rs`) vs Task Planning (`task.rs`)

```text
  AXIS 1 — PHASE PLACEMENT (plan.rs: dense u8 index, max 256/gateway, max 64/phase)
  ──────────────────────────────────────────────────────────────────────────────────
  PluginArena: Box<[LoadedPlugin]>  (index 0..N-1 as u8)
  RoutePluginPlan (indexed O(1) by route_id in velda-edge PluginTable.routes):
    ├── pre_route_hooks:     Option<Arc<[u8]>>  (<= 64 B = 1 cache line)
    ├── pre_upstream_hooks:  Option<Arc<[u8]>>  (<= 64 B = 1 cache line)
    └── post_response_hooks: Option<Arc<[u8]>>  (<= 64 B = 1 cache line)
  BackgroundPhasePlan (node-level):
    └── plugins:             Arc<[u8]>          (<= 64 B = 1 cache line)

  AXIS 2 — TASK PLANNING & DISPATCH (task.rs -> plugins.bin -> coordinator.rs)
  ──────────────────────────────────────────────────────────────────────────────────
  Each plugin declares its own PluginTaskDescriptor (plane, w_code, w_input):
    PluginTaskSpec (4 bytes, #[repr(C)]): { plugin_idx: u8, kind, plane, weight: u8 }

    ├── Non-custom plugin (w_input = 0 always):
    │     ├── w_code == 0  ──► TaskKind::None    on Frontline (hot-path inline only)
    │     └── w_code > 0   ──► TaskKind::Static  on Supervisor (health_probe) or Shadow
    │
    └── Custom plugin (mandatory w_input ∈ 0..=100):
          ├── Attached to background phase:
          │     weight = 0 + w_code + w_input (fail-fast if == 0 or > 100)
          │     ──► TaskKind::Dynamic on Shadow (greedy lightest-lane bin-packing)
          └── Attached to hot-path phases only (w_input NOT added):
                weight = 0 + w_code
                ├── w_code == 0 ──► TaskKind::Dynamic on Frontline (inline in request task)
                └── w_code > 0  ──► TaskKind::Dynamic on Shadow (e.g. async FaaS drainer)
```

### Phase Traits & Modules

| Phase | Owner Module | Hot-Path Hook | Authority / Notes |
| :--- | :--- | :--- | :--- |
| **`pre_route`** | [`src/pre_route/mod.rs`](src/pre_route/mod.rs) | `on_request(&self, req: &mut L7Request) -> Action` | Runs before upstream dispatch (`Continue`, `Respond`, `Status`, `Delay`) |
| **`pre_upstream`** | [`src/pre_upstream/mod.rs`](src/pre_upstream/mod.rs) | `try_on_upstream_request` / `on_upstream_request_async` | Auth, rate limiting, mutation, canary/mirror target selection (`targets: &mut u32`) |
| **`post_response`** | [`src/post_response/mod.rs`](src/post_response/mod.rs) | `on_response(&self, req_state, req_headers, resp)` | Response headers, CORS, cache store, compression, LLM token quota |
| **`background`** | [`src/background/mod.rs`](src/background/mod.rs) | *(None — node-global background only)* | `Static` managed tasks on `Supervisor` (`health_probe`) or `Shadow` (`log`/`metrics`/`trace` exporters) |
| **`custom`** | [`src/custom/mod.rs`](src/custom/mod.rs) | `CustomPlugin` static enum across all phases | Attachable to any traffic phase (`pre_route`, `pre_upstream`, `post_response`) and/or `background` with mandatory generic `task_weight` |

### Unified `task_weight` Contract (`0..=100`)

- **Single source of truth**: Each plugin declares its own `code_weight` and static `TaskPlane` inside its own module; `task.rs` contains zero plugin-kind branching and computes `PluginTaskSpec` strictly from `PluginTaskDescriptor`.
- **Compiled into `plugins.bin`**: `velda-sync` invokes `velda_plugin::plan_tasks_from_configs(&plugins)` to validate all hard caps (`<= 256` plugins/gateway, `<= 64` plugins/phase, `weight <= 100`, `weight > 0` for `background`) and bake `TaskPlan` into `plugins.bin`.
- **Shadow Greedy LPT Reconciliation**: [`coordinator::reconcile_plugin_tasks`](src/coordinator.rs) reads `TaskPlan` directly, sorts pending Shadow tasks descending by `spec.weight`, places each onto `select_lightest_handle(shadow)`, and tracks load via RAII `TaskWeightGuard`.
- **Per-Request One-Shot Offload**: Sporadic fire-and-forget jobs (`request_mirror`, stale revalidation in `oauth2_introspection`) use [`try_dispatch_shadow`](src/hook.rs) onto the core-local Shadow lane without creating a standing daemon.

---

## 3. Built-in Plugins Inventory

### `pre_route`
| Plugin | Protocols | `w_code` | Description |
| :--- | :---: | :---: | :--- |
| [`cors_preflight`](src/pre_route/cors_preflight/) | HTTP | `0` | Fast-path browser CORS `OPTIONS` preflight handler (204 No Content). |
| [`https_redirect`](src/pre_route/https_redirect/) | HTTP | `0` | Permanent/temporary redirect from plaintext HTTP to HTTPS. |
| [`ip_filter`](src/pre_route/ip_filter/) | All L7 | `0` | Lock-free SIMD/radix CIDR allowlist & denylist IP filtering. |
| [`method_filter`](src/pre_route/method_filter/) | HTTP | `0` | Bitmask HTTP method enforcement (`405 Method Not Allowed`). |
| [`resource_limit`](src/pre_route/resource_limit/) | HTTP | `0` | Ingress URI length, header count, and header byte-size protection. |
| [`waf_lite`](src/pre_route/waf_lite/) | HTTP | `0` | Multi-pattern Aho-Corasick/SIMD WAF inspection (SQLi, XSS, path traversal). |

### `pre_upstream`
| Plugin | Protocols | `w_code` | Description |
| :--- | :---: | :---: | :--- |
| [`api_key_auth`](src/pre_upstream/api_key_auth/) | All L7 | `0` | Constant-time API key verification (local table or external ETP store). |
| [`api_metering`](src/pre_upstream/api_metering/) | All L7 | `0` / ETP | Tiered micro-credit billing & optional distributed ETP ledger sync. |
| [`bot_detection`](src/pre_upstream/bot_detection/) | HTTP | `0` | Cross-layer 0..=100 anomaly scoring + 64B L1 / L2 `(ip, ja4)` progressive delay tarpit. |
| [`canary`](src/pre_upstream/canary/) | All L7 | `0` | Deterministic hash/header/weight-based canary upstream rerouting. |
| [`csrf`](src/pre_upstream/csrf/) | HTTP | `0` | Double-submit cookie / origin-verified CSRF token enforcement. |
| [`fault_injection`](src/pre_upstream/fault_injection/) | All L7 | `0` | Scoped latency injection and protocol-blind abort across L7 protocols. |
| [`header_mutation`](src/pre_upstream/header_mutation/) | All L7 | `0` | Explicit static header remove, overwrite, and append directly on `HeaderWorkspace`. |
| [`hmac_auth`](src/pre_upstream/hmac_auth/) | HTTP | `0` | HMAC-SHA256/512 request signature and replay-window verification. |
| [`http_cache_lookup`](src/pre_upstream/http_cache_lookup/) | HTTP | `0` | Lock-free shared-memory HTTP response cache lookup (short-circuits on HIT). |
| [`ja4_filter`](src/pre_upstream/ja4_filter/) | All L7 | `0` | TLS JA4 client fingerprint filtering directly against `req.state.ja4`. |
| [`jwt_auth`](src/pre_upstream/jwt_auth/) | All L7 | `0` / ext | Zero-alloc JWT verification (HS/RS/ES/EdDSA) with local keys or ETP JWKS background sync. |
| [`oauth2_introspection`](src/pre_upstream/oauth2_introspection/) | All L7 | `0` | RFC 7662 token introspection cache with core-local shadow revalidation (`try_dispatch_shadow`). |
| [`rate_limit`](src/pre_upstream/rate_limit/) | All L7 | `0` / ETP | Lock-striped token/sliding-window limiter & optional ETP batch sync. |
| [`request_mirror`](src/pre_upstream/request_mirror/) | All L7 | `0` | Sampled traffic mirroring offloaded via `try_dispatch_shadow`. |
| [`request_termination`](src/pre_upstream/request_termination/) | HTTP | `0` | Static edge synthetic response termination. |
| [`url_rewrite`](src/pre_upstream/url_rewrite/) | HTTP | `0` | Zero-alloc path prefix replacement and regex-free URL rewriting. |

### `post_response`
| Plugin | Protocols | `w_code` | Description |
| :--- | :---: | :---: | :--- |
| [`cors`](src/post_response/cors/) | HTTP | `0` | Dynamic origin-matched CORS response headers. |
| [`http_cache_store`](src/post_response/http_cache_store/) | HTTP | `0` | Captures eligible upstream responses into the shared cache engine. |
| [`openai_token_quota`](src/post_response/openai_token_quota/) | HTTP | `0` / dist | Zero-alloc OpenAI SSE/JSON token counter, 128B shared arena, and batch ETP micro-quota leasing. |
| [`response_compression`](src/post_response/response_compression/) | HTTP | `0` | Adaptive zstd/gzip/brotli/deflate response body compression. |
| [`response_header_mutation`](src/post_response/response_header_mutation/) | All L7 | `0` | SIMD-accelerated response header insertion, append, set-if-missing, and removal. |
| [`security_headers`](src/post_response/security_headers/) | HTTP | `0` | High-speed OWASP browser hardening headers (`HSTS`, `CSP`, `X-Frame-Options`, CORP/COOP/COEP). |

### `background`
| Plugin | Plane | `w_code` | Description |
| :--- | :---: | :---: | :--- |
| [`health_probe`](src/background/health_probe/) | `Supervisor` | `1` | Sequential inline `/livez` and `/readyz` Kubernetes probe listener. |
| [`log_exporter`](src/background/log_exporter/) | `Shadow` | `80` | Consolidated access log exporter supporting local streams and ETP sinks (ClickHouse, ES, Loki, Kafka, S3, OTLP). |
| [`metrics_exporter`](src/background/metrics_exporter/) | `Shadow` | `40` | Hybrid Prometheus OpenMetrics pull endpoint + ETP push exporter (OTLP, StatsD, DogStatsD). |
| [`trace_exporter`](src/background/trace_exporter/) | `Shadow` | `50` | Consolidated OpenTelemetry distributed span exporter via `velda-etp`. |

### `custom` (Multi-Phase + Mandatory Generic `task_weight`)
| Plugin | Protocols | `w_code` | Description |
| :--- | :---: | :---: | :--- |
| [`container`](src/custom/container/) (`custom_container`) | HTTP | `0` | In-process isolated Velda Container plugin (`velda-container`, native x86-64 JIT / portable VM on `ArenaRegion`), with per-core `u16`-indexed instances, `max_log_bytes` zero-hostcall byte log ring, and host differential overwrite. |
| [`serverless_invoke`](src/custom/serverless_invoke/) (`serverless_invoke`) | HTTP | `0` (`sync`) / `10` (`async`) | Single multi-phase FaaS invocation plugin backed by 16 pre-baked provider modules (`providers/*`), pre-baking HTTP/1.1 wire slabs, Base64 auth, and HMAC keys at `attach_etp()`. |

---

## 4. Verification

```bash
cargo fmt --check -p velda-plugin
cargo clippy -p velda-plugin --all-targets --all-features -- -D warnings
cargo test -p velda-plugin
```
