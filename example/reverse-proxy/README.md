# Velda Edge — Reverse Proxy Case Study ([Pulse](https://github.com/phucle996/pulse))

A production-style L7 Reverse Proxy & API Gateway configuration fronting **[Pulse](https://github.com/phucle996/pulse)** — an open-source 5-microservice Go + Next.js 15 social network with weighted feed replicas, real-time SSE notifications, and a built-in mixed-workload traffic simulator.

---

## Architecture & Routing Topology

```text
Clients / Pulse Traffic Simulator (http://127.0.0.1:8081)
  │
  ▼ [Listener: pulse-http (:8081, HTTP/1.1 + server streaming)]
  │  pre_route: pulse-resource-limit → pulse-waf (blocks SQLi / XSS / path traversal)
  │
  ├── /internal/*                      ──▶ pulse-block-internal (403 Forbidden, never exposed)
  ├── /api/social/auth/me              ──▶ pulse-jwt-auth (injects X-User) → social-auth (:9101)
  ├── /api/social/auth/*               ──▶ pulse-rate-limit                → social-auth (:9101)
  ├── /api/social/feed*                ──▶ pulse-rate-limit                → social-feed (:9102, :9103 WRR)
  ├── /api/social/posts*               ──▶ pulse-jwt-auth → rate-limit     → social-feed (:9102, :9103 WRR)
  ├── /api/social/search*              ──▶ pulse-rate-limit                → social-search (:9104)
  ├── /api/social/notifications/stream ──▶ pulse-jwt-auth (SSE, 15m idle)  → social-notify (:9105)
  ├── /api/social/notifications*       ──▶ pulse-jwt-auth → rate-limit     → social-notify (:9105)
  └── /*                               ──▶ social-web (:9100, embedded Next.js 15 SPA)
  │
  ▼ post_response: pulse-compress (zstd/brotli/gzip, skipped on SSE) → pulse-security-headers → pulse-cors
```

### What This Lab Demonstrates

| Capability | Config File | How Pulse Exercises It |
|---|---|---|
| **Weighted Load Balancing & Active/Passive Health** | [`upstreams.json`](upstreams.json) | Balances `social-feed` across `:9102` and `:9103` (`weighted_round_robin`, `/healthz` checks) and tracks `X-Social-Replica` distribution. |
| **Edge WAF (`waf_lite`)** | [`plugins.json`](plugins.json) | Blocks `2%` SQLi probes (`?q=union%20select%201,2,3--`) at `pre_route` with `403` before touching `social-search`. |
| **Edge JWT Fast Path (`jwt_auth`)** | [`plugins.json`](plugins.json) | Verifies HS256 Bearer tokens at the edge and maps `sub` → `x-user`, enabling Pulse's trusted gateway fast path while rejecting invalid JWTs with `401`. |
| **Internal RPC Isolation (`request_termination`)** | [`routes.json`](routes.json) | Short-circuits `/internal/*` with `403` so inter-service RPCs (`/internal/index`, `/internal/events`) can never be reached externally. |
| **Long-Lived Server-Sent Events (SSE)** | [`listeners.json`](listeners.json), [`routes.json`](routes.json) | Dedicated `/api/social/notifications/stream` route with `streaming: ["server"]`, `900s` idle timeout, and `pulse-compress` disabled so SSE frames flush immediately. |
| **Multi-Algorithm Compression (`response_compression`)** | [`plugins.json`](plugins.json) | Negotiates `zstd`, `brotli`, and `gzip` on JSON/HTML/JS responses (`>= 256 B`). |

---

## Quick Start

### 1. Clone and Run Pulse from GitHub

```bash
git clone https://github.com/phucle996/pulse.git
cd pulse
```

Follow the instructions in [`phucle996/pulse`](https://github.com/phucle996/pulse) to start PostgreSQL 16, Redis 7, and the 5 standalone services listening on ports `9100`–`9105` (`social-web :9100`, `social-auth :9101`, `social-feed :9102` & `:9103`, `social-search :9104`, `social-notify :9105`), passing the same `--jwt-secret` you configure in [`plugins.json`](plugins.json) (`pulse-jwt-auth.config.secret_key`).

### 2. Load This Gateway Bundle into Velda Edge

Apply [`listeners.json`](listeners.json), [`upstreams.json`](upstreams.json), [`plugins.json`](plugins.json), and [`routes.json`](routes.json) through the Velda Console (`http://127.0.0.1:8080`) or Control Plane ChangeOps API, then publish a release so `velda-sync` compiles and atomically reloads `velda-edge` on `:8081`.

> [!IMPORTANT]
> Update `pulse-jwt-auth.config.secret_key` in [`plugins.json`](plugins.json) to match the `--jwt-secret` used by `social-auth` (in production, seal secrets via `vseal:v1` in Control Plane).

### 3. Run Pulse's Mixed-Workload Traffic Simulator

From your cloned `pulse` directory:

```bash
go run ./cmd/simulator \
  --gateway http://127.0.0.1:8081 \
  --rps 20 \
  --duration 30s \
  --workers 8
```

Verify key edge behaviors directly with `curl`:

```bash
# 1. Public feed with zstd/gzip compression + replica header
curl -i -H "Accept-Encoding: zstd, gzip" "http://127.0.0.1:8081/api/social/feed?limit=5"

# 2. Edge WAF blocks SQLi before reaching social-search (403)
curl -i "http://127.0.0.1:8081/api/social/search?q=union%20select%201,2,3--"

# 3. Internal RPC blocked at edge (403)
curl -i "http://127.0.0.1:8081/internal/events"

# 4. Invalid JWT rejected at edge (401)
curl -i -H "Authorization: Bearer invalid.jwt.signature" "http://127.0.0.1:8081/api/social/auth/me"
```

---

## Native Reverse Proxy vs. Velda Container Mode

[`phucle996/pulse`](https://github.com/phucle996/pulse) compiles the same Go codebase to two targets:

- **Reverse Proxy Mode (this directory)**: Velda Edge proxies HTTP/1.1 + SSE traffic to the 5 standalone native binaries (`dist/pulse-*-standalone`) on `:9100`–`:9105`.
- **Velda Container Mode**: Run `make wasm` inside `pulse` to compile `dist/pulse-{web,auth,feed,search,notify}.wasm` and bind them directly as `velda-container` route targets with per-service least-privilege ETPs (`pulse-pg-*`, `pulse-redis-*`) — zero upstream TCP hops. See [`../container/README.md`](../container/README.md) for container deployment details.
