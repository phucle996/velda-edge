# `etp-session-guard` — Edge Session Auth + Rate Limiter via ETP

A stateful-at-the-edge, zero-allocation Rust (`no_std`, `wasm32-unknown-unknown`) worker demonstrating every core capability of **`velda-container`** + **`velda-etp`**:

- **Sealed `ctx.env` (`BakedEnvTable`)**: reads runtime configuration (`ETP_CACHE_ID`, `KEY_NAMESPACE`, `SESSION_HEADER`, `RATE_LIMIT_MAX`, `RATE_LIMIT_WINDOW_SEC`, `ROUTE_MODE`) directly from read-only host-baked memory.
- **Dynamic ETP Allowlist Discovery (`BakedEtpTable`)**: resolves the numeric `binding_idx` and backend `kind` (`valkey` / `redis`) by ETP ID at runtime — failing closed (`503`) if the binding is not allowlisted on the container.
- **Multi-Step Fiber-Yielding ETP Calls (`velda::etp_call`)**:
  1. `ETP_VERB_GET` `<ns>:sess:<token>` — validates session existence (`403` on miss, `503` on ETP outage).
  2. `ETP_VERB_INCR` `<ns>:rl:<client_ip>:<token>` — increments fixed-window request counter.
  3. `ETP_VERB_EXPIRE` `<ns>:rl:<client_ip>:<token>` — sets TTL on the first request (`used == 1`) of a window.
- **Dual Execution Mode**:
  - `ROUTE_MODE=serverless` (default): terminates at the edge with `200 OK` JSON + `x-ratelimit-*` / `x-velda-etp` headers (or `401` / `403` / `429` / `503`).
  - `ROUTE_MODE=middleware`: strips the raw client session header (`OP_HEADER_DEL`), injects `x-velda-session` and `x-ratelimit-*` (`OP_HEADER_SET`), and returns `ACTION_CONTINUE` to forward to an upstream backend.
- **Structured Container Logs**: emits compact log lines into `log_buf` (`ctx + 64/68/72`), surfaced in `velda-container simulate` and `velda-edge` live log streams.

---

## Request Flow

```text
Incoming HTTP Request
  │
  ├── Missing session header ────────────────────▶ 401 Unauthorized (0 ETP calls)
  ├── ETP binding not in BakedEtpTable ──────────▶ 503 Service Unavailable
  │
  ├── ETP #1: GET <ns>:sess:<token>
  │     ├── not_found ───────────────────────────▶ 403 Forbidden
  │     └── error / disabled ────────────────────▶ 503 Service Unavailable
  │
  ├── ETP #2: INCR <ns>:rl:<ip>:<token>
  │     └── used == 1 ──▶ ETP #3: EXPIRE <key> <window_sec>
  │
  ├── used > RATE_LIMIT_MAX ─────────────────────▶ 429 Too Many Requests (+ retry-after)
  │
  ├── ROUTE_MODE == "middleware" ────────────────▶ OP_HEADER_SET/DEL + ACTION_CONTINUE
  └── ROUTE_MODE == "serverless" ────────────────▶ 200 OK JSON + x-ratelimit-* headers
```

---

## Configuration (`ctx.env`)

| Variable | Default | Description |
|---|---|---|
| `ETP_CACHE_ID` | `valkey-edge` | ETP binding ID allowlisted on the container (Valkey or Redis). |
| `KEY_NAMESPACE` | `edge` | Key prefix namespace (can be stored as a `vseal:v1` sealed secret in Console). |
| `SESSION_HEADER` | `x-session-token` | Inbound request header carrying the session token. |
| `RATE_LIMIT_MAX` | `5` | Maximum requests allowed per window before returning `429`. |
| `RATE_LIMIT_WINDOW_SEC` | `60` | Fixed window TTL in seconds (also returned in `retry-after`). |
| `ROUTE_MODE` | `serverless` | `serverless` (respond `200` JSON) or `middleware` (mutate headers + `ACTION_CONTINUE`). |

---

## Build, Validate & Simulate Locally

### 1. Compile to `.wasm`

```bash
cd example/container/etp-session-guard
cargo build --release --target wasm32-unknown-unknown
```

Compiled artifact: `target/wasm32-unknown-unknown/release/etp_session_guard.wasm` (~8.4 KB raw, ~3.8 KB zstd).

### 2. Static Validation & AOT JIT Compile Check

From the repository root:

```bash
WASM_B64="$(base64 -w0 example/container/etp-session-guard/target/wasm32-unknown-unknown/release/etp_session_guard.wasm)"

printf '{"wasm_base64":"%s","serverless":true}\n' "$WASM_B64" \
  | cargo run --release -p velda-container -- validate
```

### 3. Simulate Scenarios (Offline ETP Mocks)

**A. Valid session + first request in window (`GET` → `INCR=1` → `EXPIRE` → `200 OK`)**

```bash
printf '%s\n' "{
  \"wasm_base64\": \"${WASM_B64}\",
  \"serverless\": true,
  \"bench_iterations\": 100,
  \"env\": {
    \"ETP_CACHE_ID\": \"valkey-edge\",
    \"KEY_NAMESPACE\": \"prod\",
    \"RATE_LIMIT_MAX\": \"5\",
    \"RATE_LIMIT_WINDOW_SEC\": \"60\"
  },
  \"etps\": [{ \"id\": \"valkey-edge\", \"kind\": \"valkey\" }],
  \"etp_mocks\": [
    { \"binding\": \"valkey-edge\", \"verb\": \"get\",    \"target\": \"prod:sess:tok_alice\", \"status\": \"ok\", \"body\": \"u_42:pro\" },
    { \"binding\": \"valkey-edge\", \"verb\": \"incr\",   \"target\": \"prod:rl:203.0.113.10:tok_alice\", \"status\": \"ok\", \"body\": \"1\" },
    { \"binding\": \"valkey-edge\", \"verb\": \"expire\", \"target\": \"prod:rl:203.0.113.10:tok_alice\", \"status\": \"ok\", \"body\": \"1\" }
  ],
  \"request\": {
    \"method\": \"GET\",
    \"path\": \"/api/v1/profile\",
    \"client_ip\": \"203.0.113.10\",
    \"headers\": { \"x-session-token\": \"tok_alice\" }
  }
}" | cargo run --release -p velda-container -- simulate
```

**B. Rate-limit exceeded (`INCR=6 > 5` → `429 Too Many Requests` + `retry-after: 60`)**

Change the `incr` mock `"body"` from `"1"` to `"6"` — the worker skips `EXPIRE`, emits `warn event=rate_limited`, and responds `429`.

**C. Middleware mode (`ROUTE_MODE=middleware` → `ACTION_CONTINUE` + `header_diff`)**

Add `"ROUTE_MODE": "middleware"` to `env` — the worker strips `x-session-token`, adds `x-velda-session`, `x-ratelimit-limit`, and `x-ratelimit-remaining`, and returns `"action": "continue"`.

---

## Deploying Against Live Valkey / Redis in Velda Edge

1. In **Console → ETP**, create a `valkey` (or `redis`) ETP resource named `valkey-edge` pointing to your Valkey/Redis instance (credentials sealed via `vseal:v1`).
2. In **Console → Containers**, upload `etp_session_guard.wasm`, attach `valkey-edge` to the container's **ETP Allowlist**, and set `ctx.env` values (`KEY_NAMESPACE`, `RATE_LIMIT_MAX`, `ROUTE_MODE`).
3. Bind the container to an HTTP Route and merge the ChangeOps PR — `velda-edge` pools persistent RESP2 connections to Valkey and suspends/resumes the Wasm fiber asynchronously on every `velda::etp_call`.
