# `serverless_invoke` (`custom/serverless_invoke`)

Single multi-phase **Serverless / FaaS Invocation** plugin connecting Velda Edge to **16 Serverless ETP providers** via per-provider pre-baked HTTP/1.1 wire slabs and persistent keep-alive `StreamPool`s.

```text
  Cold Attach (attach_etp)
  ─────────────────────────────────────────────────────────────────────────────
  EtpInstance (Typed <Provider>EtpConfig + StreamPool) ──► BakedProvider::bake_from_backend(...)
        ├── Pre-bakes Host, Connection, Content-Type, Auth (Bearer / Basic Base64 /
        │   X-Api-Key / CF-Access-* / X-Amz-* / X-TC-*), custom & extra headers
        │   into ONE contiguous Box<[u8]> wire slab
        ├── Pre-compiles ring::hmac::Key (AWS4, ACS3, TC3, OpenFaaS/Generic HMAC)
        └── Pre-resolves fixed target path & query bytes when function_name/path set

  Hot Path (Frontline velda-worker-{i}) & Async Drainer (Shadow velda-shadow-{i})
  ─────────────────────────────────────────────────────────────────────────────
  ├── invocation_mode: "sync"  (w_code = 0)
  │     Frontline ──► provider.build_http1_request(&input) (memcpy slab + body/sig)
  │               ──► StreamPool::acquire() ──► FaaS ──► decode_faas_response()
  └── invocation_mode: "async" (w_code = 10)
        Frontline ──► mpsc::try_send(input) (<100 ns) ──► 202 Accepted (or Continue in post_response)
        Shadow    ──► Dynamic task (weight = 0 + 10 [+ w_input if background]) drains queue
```

---

## 1. What This Plugin Does

Instead of multiplying 16 separate plugins per cloud vendor, Velda uses **one `serverless_invoke` plugin** paired with **16 ETP provider transports** (`aws_lambda`, `gcp_cloud_functions`, `gcp_cloud_run`, `azure_functions`, `cloudflare_workers`, `vercel_functions`, `supabase_edge`, `deno_deploy`, `fastly_compute`, `netlify_functions`, `openwhisk`, `openfaas`, `knative`, `alibaba_fc`, `tencent_scf`, `http_faas`):

- **16 isolated pre-baked providers** under [`providers/`](providers/): every provider lives in its own module and pre-bakes static HTTP/1.1 wire headers, Base64 credentials, fixed invocation URLs, and `ring::hmac::Key` instances once during `attach_etp()`.
- **Sync & Async execution**: `sync` awaits the FaaS response and decodes raw HTTP or AWS API Gateway v2 JSON responses; `async` enqueues onto a bounded `mpsc` channel on Frontline and drains on Shadow without blocking traffic.
- **Multi-phase (`custom`)**: Attachable to `pre_route`, `pre_upstream`, `post_response` (response transformation or fire-and-forget webhook), and/or node-level `background`.

---

## 2. Where It Sits in Velda Edge

- **Phase (`custom`)**: Attachable to `pre_route`, `pre_upstream`, `post_response` on any HTTP route (HTTP/1.1, HTTP/2, HTTP/3), and/or `background` (`run_in_background: true`).
- **Worker Placement (`task.rs` / `TaskPlan`)**:
  - `w_code`: **`10`** when `invocation_mode == "async"`, **`0`** when `invocation_mode == "sync"`.
  - **Hot-path only (`run_in_background: false`)**: `w_input` is ignored (`weight = 0 + w_code`).
    - `sync`: `Dynamic` on `Frontline` (`weight = 0`), executes directly in the request task.
    - `async`: Frontline enqueues non-blocking + 1 `Dynamic` drainer task on `Shadow` with `weight = 10`.
  - **Background attached (`run_in_background: true`)**: `effective_weight = 0 + w_code + w_input` (must be `1..=100`) → `Dynamic` task on `Shadow` via `select_lightest_handle`.
- **Protocol Restriction**: Strictly HTTP family (`SupportedProtocols::ALL_HTTP`).

---

## 3. Requirements & Prerequisites

- An enabled Serverless ETP transport in `etp.json` (one of the 16 supported FaaS ETP kinds) referenced by `etp_id`.
- **100% Explicit Config**: All 17 fields of `ServerlessInvokeConfig` MUST be explicitly present (`#[serde(deny_unknown_fields)]`, zero `#[serde(default)]`, zero silent fallbacks).

---

## 4. Quick Start Configuration

```json
{
  "id": "faas-orders-lambda",
  "kind": "serverless_invoke",
  "config": {
    "etp_id": "aws-lambda-orders",
    "task_weight": 0,
    "run_in_background": false,
    "function_name": "orders-processor",
    "qualifier": "prod",
    "path_override": null,
    "invocation_mode": "sync",
    "payload_format": "api_gateway_v2",
    "timeout_ms": 5000,
    "max_request_body_bytes": 1048576,
    "max_response_body_bytes": 4194304,
    "forward_request_body": true,
    "forward_headers": [],
    "strip_headers": ["cookie"],
    "extra_headers": {},
    "fallback_behavior": "fail_closed",
    "async_queue_capacity": 1024
  }
}
```

---

## 5. Documentation Directory

- [RUNBOOK.md](RUNBOOK.md) — Strict 17-field parameter reference, provider matrix, recipes, and incident triage.
- [ARCHITECTURE.md](ARCHITECTURE.md) — `BakedProvider` static-dispatch architecture, pre-baked wire slabs, cryptographic key caching, keep-alive retry, and response decoding.
- [TEST.md](TEST.md) — Verified `cargo test` commands and passing AWS Lambda SigV4 & OpenFaaS async HMAC tests.
