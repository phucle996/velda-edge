# Request Termination Plugin (`request_termination`)

**`request_termination`** short-circuits HTTP requests during the `pre_upstream` phase with a pre-compiled synthetic HTTP response, completely bypassing upstream connection acquisition and backend network I/O.

```text
  Sync / Compile Time
    JSON Config ─► validate_request_termination_config()  [#[serde(deny_unknown_fields)]]
                     └─► RequestTerminationPlugin (base_response: L7Response in #[repr(C, align(64))])

  Frontline Worker Hot Path (PreUpstreamPlugin, SupportedProtocols::ALL_HTTP, pbww == 0)
    on_upstream_request(_req, _targets)
      └─► Action::Respond(self.base_response.clone())   [PooledHeaderBlock + Bytes refcount]
            └─► run_pre_upstream_plugins_async sets targets = 0xFFFF_FFFF (cancels primary & mirror)
                  └─► velda-edge injects x-request-id, executes post_response plugins, writes wire response
```

---

## 1. What This Plugin Does

- **Zero-Backend Synthetic Responses**: Immediately returns any configured HTTP status (`200..=599`), response body (`Bytes` or `Body::Empty`), `Content-Type`, and custom static headers (`Location`, `Retry-After`, `Cache-Control`, etc.) directly from edge memory.
- **Pre-Compiled Response Framing**: Validated, sorted custom headers, MIME `Content-Type`, exact byte-accurate `Content-Length`, and zero-copy `Bytes` payload are assembled once at reload/sync compilation into `base_response: L7Response`.
- **Pipeline-Integrated Short-Circuit**: Returning `Action::Respond` cancels both primary and mirror upstream forwarding (`targets = TARGETS_CANCELLED`), while still letting `velda-edge` attach live request correlation (`x-request-id`) and execute downstream `post_response` plugins (e.g., CORS headers, security headers, observability logging).

---

## 2. Where It Sits in Velda Edge

| Property | Specification |
| :--- | :--- |
| **Phase & Hook** | `pre_upstream` (`on_upstream_request(&self, _req, _targets) -> Action::Respond(...)`) |
| **Background Weight** | `pbww() == 0` (runs inline on `velda-worker-{i}`; zero background shadow tasks) |
| **Supported Protocols** | `SupportedProtocols::ALL_HTTP` (`http/1.1`, `http/2`, `http/3`; rejected cleanly on `raw` / `grpc` listeners) |
| **Capability** | `PluginCapability::default()` (`header: AccessLevel::None`, `payload: AccessLevel::None`) |
| **Bypass vs Upstream/Mirror** | Short-circuits before Phase 5; `run_pre_upstream_plugins_async` clears `targets = 0xFFFF_FFFF`, skipping both primary and `request_mirror` |

---

## 3. Requirements & Prerequisites

1. **HTTP Protocol Context**: Only attach to HTTP routes (`http/1.1`, `http/2`, `http/3`). Non-HTTP routes fail validation because `SupportedProtocols::ALL_HTTP` enforces HTTP wire semantics.
2. **All 4 Fields Mandatory**: Declared under `plugins.json` with `#[serde(deny_unknown_fields)]` — unknown or missing keys fail config compilation before runtime publication.
3. **Upstream Declaration on Route**: Even when `request_termination` unconditionally short-circuits every request, `routes.json` schema still resolves a route's nominal `upstream` unless empty routing applies.

---

## 4. Quick Start Configuration

```json
{
  "schema_version": 1,
  "plugins": [
    {
      "id": "request_termination",
      "config": {
        "status_code": 503,
        "body": "{\"error\": \"Service undergoing scheduled maintenance\"}",
        "content_type": "application/json",
        "headers": {
          "Retry-After": "300"
        }
      }
    }
  ]
}
```

Attach via `routes.json`:

```json
{
  "id": "maintenance-route",
  "kind": "l7",
  "listener": "http-in",
  "match": { "path_prefix": "/" },
  "upstream": "backend-http1",
  "plugins": {
    "pre_upstream": ["request_termination"],
    "post_response": []
  }
}
```

---

## 5. Documentation Directory

| Document | Audience & Scope |
| :--- | :--- |
| [**RUNBOOK.md**](file:///home/phucle/.gemini/antigravity/worktrees/velda-edge/background_plugin_development/crates/velda-plugin/src/pre_upstream/request_termination/RUNBOOK.md) | 4-field schema constraints, RFC 9110/9112 bodyless rules, forbidden header list, recipes & triage |
| [**ARCHITECTURE.md**](file:///home/phucle/.gemini/antigravity/worktrees/velda-edge/background_plugin_development/crates/velda-plugin/src/pre_upstream/request_termination/ARCHITECTURE.md) | `#[repr(C, align(64))]` layout, `HeaderWorkspace::empty`, `PooledHeaderBlock`, `Bytes` `lock incq`, `Action::Respond` vs `Action::Status` |
| [**BENCHMARK.md**](file:///home/phucle/.gemini/antigravity/worktrees/velda-edge/background_plugin_development/crates/velda-plugin/src/pre_upstream/request_termination/BENCHMARK.md) | 6-scenario x 5-tier benchmark specification (`*[TBD]*` KVM runs) & verified `x86-64-v3` release ASM audit |
| [**TEST.md**](file:///home/phucle/.gemini/antigravity/worktrees/velda-edge/background_plugin_development/crates/velda-plugin/src/pre_upstream/request_termination/TEST.md) | Verified unit tests (`cargo test -p velda-plugin --lib pre_upstream::request_termination`) |
