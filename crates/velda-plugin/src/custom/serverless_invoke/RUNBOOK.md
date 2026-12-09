# `serverless_invoke` — Operations & Configuration Runbook

---

## 1. Configuration Philosophy (100% Explicit, Zero Fallback)

`ServerlessInvokeConfig` enforces `#[serde(deny_unknown_fields)]` with **zero `#[serde(default)]`** and explicit presence validation on all 17 keys (`REQUIRED_KEYS` in [validation.rs](validation.rs)). Omitting any key (even nullable keys like `function_name`, `qualifier`, `path_override`, which must be explicitly `null` if unused) fails validation immediately at Control Plane save and `velda-sync` compilation.

---

## 2. Parameter Reference (All 17 Required Keys)

| Field | Type | Constraints | Description |
| :--- | :---: | :--- | :--- |
| `etp_id` | `String` | Non-empty ETP ID | References one of the 16 Serverless ETP transports. |
| `task_weight` | `u8` | `0..=100` (UI default `0`) | Generic `custom` phase input weight (`w_input`). Added to `w_code` only when `run_in_background: true`. |
| `run_in_background` | `bool` | `true` \| `false` | Attaches the plugin to node-level `background` phase (`effective = 0 + w_code + w_input` must be `1..=100`). |
| `function_name` | `String \| null` | Explicit string or `null` | Overrides ETP `default_function`. |
| `qualifier` | `String \| null` | Explicit string or `null` | AWS Lambda alias / version (`?Qualifier=...`). |
| `path_override` | `String \| null` | Must start with `/` if non-empty | Explicit target URI path overriding provider path synthesis. |
| `invocation_mode` | `enum` | `"sync"` \| `"async"` | `sync` awaits FaaS response (`w_code = 0`); `async` pushes to bounded queue & drains on Shadow (`w_code = 10`). |
| `payload_format` | `enum` | `"raw_http"` \| `"api_gateway_v2"` \| `"json_envelope"` | Request/response payload framing contract. |
| `timeout_ms` | `u64` | `50..=120_000` | End-to-end FaaS invocation timeout in milliseconds. |
| `max_request_body_bytes` | `usize` | `0..=16_777_216` | Maximum inbound body forwarded; oversized requests reject with `413 Payload Too Large`. |
| `max_response_body_bytes` | `usize` | `1024..=16_777_216` | Maximum response body read from FaaS (Content-Length, chunked, or EOF-framed). |
| `forward_request_body` | `bool` | `true` \| `false` | When `false`, skips reading request/response payload (keeps passthrough capability). |
| `forward_headers` | `Vec<String>` | Empty = forward all non-stripped | Explicit allowlist of inbound header names (case-insensitive). |
| `strip_headers` | `Vec<String>` | Lowercased at load | Inbound headers stripped before forwarding (e.g. `["cookie"]`). |
| `extra_headers` | `Map / Pairs` | No CR/LF allowed | Static headers pre-baked into the provider's HTTP/1.1 wire slab at `attach_etp()`. |
| `fallback_behavior` | `enum` | `"fail_closed"` \| `"fail_open"` | Required explicit error policy: `fail_closed` returns `502`/`504`/`429`; `fail_open` returns `Action::Continue`. |
| `async_queue_capacity` | `usize` | `1..=65_536` | Bounded `mpsc` channel depth for `invocation_mode: "async"`. |

---

## 3. Supported ETP Providers (`providers/`)

| ETP Kind | Provider File | Wire / Auth Protocol |
| :--- | :--- | :--- |
| `aws_lambda` | `providers/aws_lambda.rs` | `/2015-03-31/functions/{fn}/invocations`, AWS SigV4 (`AWS4-HMAC-SHA256`) or Bearer, Lambda `X-Amz-Function-Error` detection |
| `alibaba_fc` | `providers/alibaba_fc.rs` | Alibaba ACS3 (`ACS3-HMAC-SHA256`) or generic Bearer/API-Key/HMAC |
| `tencent_scf` | `providers/tencent_scf.rs` | Tencent Cloud TC3 (`TC3-HMAC-SHA256`) JSON RPC (`X-TC-Action: Invoke`) or HTTP trigger |
| `openfaas` | `providers/openfaas.rs` | `/function/{fn}` (`sync`) / `/async-function/{fn}` (`async`) + pre-baked HMAC (`X-Hub-Signature`) |
| `openwhisk` | `providers/openwhisk.rs` | `/api/v1/namespaces/{ns}/actions/{action}?blocking=...&result=true` or `/api/v1/web/...` + pre-baked Basic Base64 |
| `cloudflare_workers` | `providers/cloudflare_workers.rs` | Pre-baked `CF-Access-Client-Id` / `CF-Access-Client-Secret` + generic auth/HMAC |
| `knative` | `providers/knative.rs` | Pre-baked `Host: <service_host>` + generic auth/HMAC |
| `gcp_cloud_functions`, `gcp_cloud_run`, `azure_functions`, `vercel_functions`, `supabase_edge`, `deno_deploy`, `fastly_compute`, `netlify_functions`, `http_faas` | Dedicated `providers/<kind>.rs` | `StandardHttpBaked`: pre-baked `Host`, `Connection`, `Authorization` (Bearer/Basic), API key header (`x-functions-key`/`apikey`/`X-Api-Key`), custom/extra headers, and optional HMAC |

---

## 4. Incident Triage Playbook

1. **Symptom**: `413 Payload Too Large` before FaaS is called.
   - **Cause**: Request body exceeds `max_request_body_bytes`.
   - **Resolution**: Increase `max_request_body_bytes` (up to `16_777_216`) or set `forward_request_body: false` for header-only triggers.
2. **Symptom**: `429 Too Many Requests` (`serverless async queue full`) in `async` mode.
   - **Cause**: Downstream FaaS latency exceeded drain rate and filled `async_queue_capacity`.
   - **Resolution**: Increase `async_queue_capacity`, verify ETP connection pool size, or set `run_in_background: true` with a higher `task_weight` so Shadow bin-packing isolates the drainer onto a dedicated core.
3. **Symptom**: `502 Bad Gateway` with Lambda JSON error body even though Lambda returned HTTP `200`.
   - **Cause**: `decode_faas_response` detected `X-Amz-Function-Error` header or `{ "errorMessage", "errorType" }` Lambda unhandled-exception envelope.
   - **Resolution**: Inspect the returned Lambda stack trace / logs; Velda deliberately converts unhandled Lambda crashes to `502` rather than returning a false `200 OK`.
