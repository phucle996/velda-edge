# `serverless_invoke` — Deep Architecture

---

## 1. Static-Dispatch `BakedProvider` Architecture

All 16 FaaS providers live in dedicated files under [`providers/`](providers/) and dispatch statically through a single tagged enum `BakedProvider` ([providers/mod.rs](providers/mod.rs)) — zero `Box<dyn Provider>` vtables and zero `EtpKind` matching per request.

```text
  AttachedFaas (stored in OnceLock<AttachedFaas>, set once in attach_etp())
  ├── provider: BakedProvider   (16 concrete pre-baked structs, static dispatch)
  └── pool:     Arc<StreamPool> (velda-etp persistent keep-alive TLS/TCP pool)
```

---

## 2. Cold-Time Wire Baking (`attach_etp()`)

Every static artifact is pre-computed **once** during `BakedProvider::bake(&plugin_cfg, &etp_cfg)` and stored as immutable, contiguous `Box<[u8]>` slabs or pre-initialized `ring::hmac::Key` values:

1. **Pre-Baked HTTP/1.1 Static Header Slab (`Box<[u8]>`)**:
   - `bake_static_headers_wire` pre-formats `Host`, `Connection: keep-alive`, forced `Content-Type: application/json` (when using `api_gateway_v2` / `json_envelope` / Lambda / OpenWhisk RPC / Tencent RPC), `etp.custom_headers`, `plugin.extra_headers`, provider-specific headers (`CF-Access-*`, `X-Amz-Invocation-Type`, `X-Amz-Security-Token`, `X-TC-Action`/`Version`/`Region`), and static `Authorization` (`Bearer` or pre-Base64-encoded `Basic`) + `api_key_header` into **one contiguous byte buffer**.
   - Hot path performs a single `extend_from_slice(&self.static_headers)` (`memcpy`) instead of per-request string formatting or Base64 encoding.
2. **Pre-Baked Target Path & Query (`BakedPath`)**:
   - When `path_override`, `function_name`, or `etp.default_function` is known at attach time, the exact wire path (`BakedPath::Fixed(Box<[u8]>)`) and fixed query (`Qualifier=...`, `blocking=...&result=true`) are baked once.
   - Only dynamic fallback routes (`BakedPath::BasePrefix`) join `base_path` + `input.path` per request.
3. **Pre-Compiled Cryptographic Keys & Stack Hashing**:
   - **AWS Lambda (`aws_lambda.rs`)**: Pre-bakes `hmac::Key` over `b"AWS4" + secret_key`, `scope_suffix` (`/{region}/lambda/aws4_request`), and static `signed_headers` slice.
   - **Alibaba FC (`alibaba_fc.rs`)**: Pre-bakes `hmac::Key` over `secret_key` (zero `hmac::Key::new` on hot path).
   - **Tencent SCF (`tencent_scf.rs`)**: Pre-bakes `POST / HTTP/1.1\r\n...` full request prefix, `canonical_prefix`, and `hmac::Key` over `b"TC3" + secret_key`.
   - **OpenFaaS & Generic HMAC (`BakedHmac`)**: Pre-bakes `hmac::Key` and `"<header>: sha256="` prefix bytes.
   - All SHA-256 digests and HMAC-SHA256 hex encodings write directly into stack-allocated `[u8; 64]` buffers via `velda_plugin::wire_baked::format_hex64` and `itoa::Buffer` for `Content-Length` / timestamps.

---

## 3. Transport Resilience & Multi-Phase Execution

- **Stale Keep-Alive Single-Retry (`invoke_baked`)**: If a pooled `EtpStream` returns `UnexpectedEof` / `ConnectionReset` / `BrokenPipe` / `ConnectionAborted` before **any response byte** is received (`!received_any_byte`), the dead lease is recycled in background and the request retries once on a fresh stream (`pool.connect_fresh_stream()`). If any byte was already read, no retry occurs (preventing duplicate non-idempotent FaaS execution).
- **Multi-Phase Semantics**:
  - `pre_route` & `pre_upstream`: Extracts inbound `L7Request` (headers + optional body) → sync returns `Action::Respond(decoded)` (or error policy); async enqueues via `try_send` and returns `202 Accepted`.
  - `post_response`: Extracts `L7Response` (injecting `x-velda-response-status`) → sync replaces `resp` with the decoded FaaS response; async pushes fire-and-forget to the queue without mutating `resp`.
  - `background`: `spawn_task_with_weight(handle, shutdown, spec.weight)` runs the `tokio::select!` queue drainer (for `async`) on the assigned `Shadow` worker lane under `TaskWeightGuard`.
