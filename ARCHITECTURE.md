# Velda Edge — Architecture Specification

This document describes the architecture, invariants, memory model, and request/background workflows across all four pillars of **Velda Edge** (**Traffic**, **ETP**, **Container**, **AI Gateway**). Companion documents: [Hourglass Model](docs/HOURGLASS_MODEL.md), [Self-Hosting](docs/SELF_HOSTING.md), [Pipe Strategies](docs/pipe/README.md), [Connection Storms](docs/CONNECTION_STORMS_AND_UPSTREAM_THRASHING.md), [AI Gateway](crates/velda-ai/README.md), [Containers](crates/velda-container/README.md), [Engineering Rules](AGENTS.md).

---

## 1. System Tiers

```text
 ┌────────────────────────────────────────────────────────────────────────┐
 │ CONSOLE        React 19.3 + TypeScript + Vite 8 + Tailwind v4          │
 └───────────────────────────────────┬────────────────────────────────────┘
                                     │ HTTP / JSON
 ┌───────────────────────────────────▼────────────────────────────────────┐
 │ CONTROL PLANE  Go 1.27, Clean Architecture, PostgreSQL (pgx/v5)/SQLite │
 │  - team RBAC, hierarchical ETP ownership, change requests, alerts      │
 │  - seals Data Plane secrets with dp-seal.pub (vseal:v1)                │
 │  - publishes immutable versioned releases                              │
 └───────────────────────────────────┬────────────────────────────────────┘
                                     │ velda-sync: stage → validate → LKG
 ┌───────────────────────────────────▼────────────────────────────────────┐
 │ DATA PLANE     Rust 1.98 / Edition 2024 (24 crates in crates/)         │
 │  - serves from an in-memory ArcSwap<Runtime>                           │
 │  - unseals vseal:v1 strictly in RAM using dp-seal.key                  │
 │  - autonomous: boots and serves from local LKG with no Control Plane   │
 └────────────────────────────────────────────────────────────────────────┘
```

`velda-sync` owns configuration staging, validation, and domain-isolated LKG artifacts (`listeners.bin`, `routes.bin`, `upstreams.bin`, `containers.bin`, `ai.bin`, `plugins.bin`, `tls.bin`, `etp.bin`). `velda-edge` loads these artifacts at boot and on IPC reload, compiles a `Runtime`, and publishes it atomically.

---

## 2. Core Model & Invariants

### 2.1 Hourglass & 4-Pillar Dispatch

```text
               DOWNSTREAM INGRESS (top cone)
   [ HTTP/1.1 | HTTP/2 | HTTP/3 | gRPC TCP/UDP | Raw L4 | ETP | AI (H1/H2/H3) ]
   ↳ listeners pre-bound by velda-ingress, protocol declared in config
                  \                                       /
                   ▼                                     ▼
        ┌─────────────────────────────┐     ┌──────────────────────────────┐
        │   TRAFFIC / CONTAINER / ETP │     │   DEDICATED AI GATEWAY       │
        │  Narrow Waist: Route Lookup │     │  OpenAI Scan · Auth · Guard  │
        │  (listener, host/path/meth) │     │  Micro-Quota · 2-Tier Cache  │
        └──────────────┬──────────────┘     └──────────────┬───────────────┘
                       │                                   │
                       ▼                                   ▼
   [ Upstream Pools | .wasm Containers | ETP Pools ]   [ LLM & Embed Pools ]
```

See [Hourglass Model](docs/HOURGLASS_MODEL.md) for the mental model and anti-patterns.

### 2.2 Hot-Path Invariant (Zero-IO in Serving)

Request processing never parses JSON configuration, performs config file I/O, calls the Control Plane, validates dynamic schemas, or compiles configuration. All of that happens in `velda-sync` / `velda-edge` before a snapshot is published.

### 2.3 Flat Workflows

```text
Traffic:    decode → pre_route → route → pre_upstream → upstream/container/etp → post_response → encode
AI Gateway: decode → path/body scan → AI key auth → input guardrail → micro-quota → L1/L2 cache → LLM SSE stream + output guardrail + token charge
```

State lives in structs, behavior in functions, boundaries in modules. Each pipeline strategy module is self-contained from step 1 to the end without ad-hoc glue in parent modules.

### 2.4 Protocol & Pipeline Isolation

- Listeners declare their application protocol explicitly: `raw` → L4 direct forward, `http` → HTTP pipeline, `grpc` → dedicated gRPC pipeline, `etp` → ETP ingress router, `ai` → dedicated AI Gateway pipeline.
- No payload or header sniffing decides protocol on the hot path.
- `http` listeners never evaluate gRPC routes; `grpc` listeners never evaluate HTTP routes; `ai` listeners bypass the generic HTTP router and execute exclusively inside the AI pipeline.

### 2.5 Canonical Vocabulary

`Endpoint` (`velda_core::Endpoint`) means only a **physical backend destination** (`address`, `weight`). Listener ports are `Listener`/`Binding`, client sockets are `Peer`/`ClientAddr`, HTTP paths are `Route`/`Path`/`Prefix`.

### 2.6 Single Ingress Header Enrichment

`x-forwarded-*` / `x-real-ip` are enriched exactly once at the downstream entrypoint, before route matching and plugin phases. Upstream pipe strategies only forward headers.

---

## 3. Request Pipeline (Traffic Pillar)

```text
CLIENT
  │
  ▼
1. INGRESS  (velda-ingress, velda-sock, velda-xdp, velda-tls)
   • accept on pre-bound listener shards
   • optional downstream TLS; ALPN validated against declared protocol
   • hand off to the pipeline for that listener id (no guessing)
  │
  ▼
2. PIPELINE (velda-http1 / http2 / http3 / grpc, or raw L4)
   • decode wire frames
   • enrich forwarding headers (once)
   • run pre_route plugins
   • route lookup → dense route id → target (Upstream | Container | ETP)
   • run pre_upstream plugins
  │
  ▼
3. EXECUTION TARGET
   • Upstream (velda-upstream / velda-lb / velda-connection-pool):
     circuit breaker → single-round LB → pool HIT/connector MISS → pipe → RAII release
   • Container (velda-container):
     per-core arena checkout → x86-64 JIT .wasm execution → sealed env + ETP allowlist → arena reset
   • ETP (velda-etp):
     direct dispatch to pre-compiled ETP connector pool
  │
  ▼
4. post_response plugins → encode → CLIENT
```

---

## 4. In-Memory Runtime

```text
SharedRuntime = Arc<ArcSwap<Runtime>>

Runtime (revision: u64)
├── config            declarative domains loaded from *.bin:
│                     listeners · routes · upstreams · containers · ai · plugins · tls · etps
├── router            protocol-isolated route tables (l4, http1, http2, http3, grpc)
├── pipelines         PipelineTable: listener id → TcpPipeline | UdpPipeline
├── upstreams         UpstreamTable: protocol-isolated (tcp, udp, http1, http2, http3, grpc)
├── containers        Arc<ContainerTable>: compiled .wasm workers + MMU sandboxes + per-core arenas
├── route_to_upstream Box<[u16]>: dense route index → dense upstream index
├── tls_server        pre-compiled downstream TLS engine
├── tls_client        pre-compiled upstream TLS engine
├── plugins           Arc<PluginTable>: pre-bound route plugin plans & background tasks
├── overload          Arc<OverloadTracker>: memory/connection shed state
├── memory_arena      Arc<MemoryArena> + io_owner
├── etp_table         Arc<EtpRegistry>: pooled external transport connectors
├── etp_router        Arc<EtpRouter>: dedicated ETP listener dispatch
└── ai                Arc<AiGatewayRuntime>: AI listeners, SHA-256 key tables, quota ledgers, guardrails, 2-tier caches
```

### 4.1 Dense IDs and Catalogs

`RouteId` and `UpstreamId` are dense `u16` indices with an `UNASSIGNED` sentinel. `velda_edge::runtime::lut` builds, at bootstrap and on every reload:

- `route_to_upstream`: direct indexed mapping, no string lookup on the hot path.
- `RouteCatalog` (`velda-router`) and `UpstreamCatalog` (`velda-upstream`): 4 KB page-aligned byte catalogs mapping dense IDs back to names for logging and tracing (`unmatched` when unassigned).

### 4.2 Upstream Ownership

- Every upstream owns its private load balancer, timeouts, health tracker, and connection pool. Pools are never shared across upstreams.
- Backend endpoints are pre-resolved into `Vec<Endpoint>` by `velda-discovery`.
- TLS client engines, SNI targets, pipe strategy, and kernel acceleration paths are compiled into the upstream at snapshot build time.
- Pool kinds: sharded sequential pool (HTTP/1.1, TCP) and multiplexed pool (HTTP/2, HTTP/3, gRPC).

### 4.3 Atomic Swap

```text
Active snapshot (gen N)  ──ArcSwap::store──►  Candidate (gen N+1)
```

- Reads are a wait-free atomic pointer load with zero allocation.
- In-flight requests finish on generation `N`; new requests observe `N+1` with no resets or drops.

---

## 5. Plugin System (`velda-plugin`)

Plugins belong to one phase and are bound to routes ahead of time (`RoutePluginPlan`).

| Phase | When | Plugins |
|---|---|---|
| `pre_route` | after decode, before route lookup | `cors_preflight`, `https_redirect`, `ip_filter`, `method_filter`, `resource_limit`, `waf_lite` |
| `pre_upstream` | after route, before target dispatch | `api_key_auth`, `api_metering`, `bot_detection`, `canary`, `csrf`, `fault_injection`, `header_mutation`, `hmac_auth`, `http_cache_lookup`, `ja4_filter`, `jwt_auth`, `oauth2_introspection`, `rate_limit`, `request_mirror`, `request_termination`, `url_rewrite` |
| `post_response` | on response, before encode | `cors`, `http_cache_store`, `response_compression`, `response_header_mutation`, `security_headers` |
| `background` | on shadow workers, never in the request path | `health_probe`, `log_exporter`, `metrics_exporter`, `trace_exporter` |

Traffic-phase hooks have constrained authority: `Action::Continue`, `Action::Respond`, `Action::Reject`. Early rejections use a header workspace with a per-header visibility bit so blocked requests emit only explicit escape headers (`Retry-After`, `x-ratelimit-*`, `WWW-Authenticate`, `x-request-id`) and never leak upstream-bound headers. Details: [`crates/velda-core/ARCHITECTURE.md`](crates/velda-core/ARCHITECTURE.md).

---

## 6. Workers: Frontline and Shadow

Every CPU core hosts a pair of threads pinned to that core:

```text
┌──────────────────────────────── CPU CORE k ────────────────────────────────┐
│  FRONTLINE  velda-worker-{k}  (SCHED_OTHER)   SHADOW  velda-shadow-{k}      │
│  serves downstream traffic                    (SCHED_IDLE)                  │
│  upstream.acquire(): lane k HIT/MISS          prewarm_lane(k), background   │
│  no warmup, no task boxing, no channels       plugins, log/trace shipping   │
│                    └───────── sharded connection pool, lane k ─────────┘   │
└────────────────────────────────────────────────────────────────────────────┘
```

- **Frontline**: serves traffic only. `acquire()` is flat and zero-coordination (lane HIT reuses immediately; MISS connects directly). Spawning warmup tasks or synchronizing with logistics tasks on the hot path is strictly forbidden.
- **Shadow**: runs under `SCHED_IDLE` on the same core, executing `prewarm_lane(k)` at startup, reload, and every 2 s, draining per-core SPSC telemetry rings, and running background exporters/probes.
- **Resilient outbound background I/O**: shippers enforce bounded queues, explicit `velda_tls::ClientTlsConfig`, progressive exponential backoff, and cooldown/reconnect cycles.

---

## 7. Observability (`velda-observability`)

| Subsystem | Data | Transport |
|---|---|---|
| `metrics` | cacheline-aligned, per-core sharded counters, histograms, and pool gauges (Traffic, Container, AI Gateway) | in-memory store exported via `metrics_exporter` (Prometheus, OTLP, StatsD) |
| `logs` | 256-byte `AccessLogRecord` | per-core `SpscLogRing`, drained in batches into `LogStore`, shipped via `log_exporter` (Stdout, Loki, OTLP, Kafka) |
| `traces` | 64-byte `SpanRecord` | per-core `SpscSpanRing`, drained into `TraceStore`, shipped via `trace_exporter` (OTLP) |

Records store dense integer IDs and timestamps from `velda_core::clock` (`coarse_sec()` for TTL/expiry, `fast_now()` / `fast_elapsed_ns()` via calibrated Invariant TSC `rdtsc`/`cntvct_el0` for latency histograms).

---

## 8. Upstream vs Protocol Subsystems

| | Upstream (`velda-upstream`, `velda-edge/src/upstream/`) | Protocol crates (`velda-http1/2/3`, `velda-grpc`, `velda-edge::tcp`) |
|---|---|---|
| Question | **When and who** | **How** |
| Owns | endpoint selection (`velda-lb`), health & circuit breaking, pool leasing, idle eviction, GOAWAY handling | socket creation, kernel tuning, TLS/ALPN/QUIC handshakes, connection drivers, wire codecs, pipe strategies |
| Must never | create/bind sockets, set kernel flags, run handshakes, parse wire frames | choose backends, manage pool lifecycle/endpoint health, fail over across endpoints |

### Circuit Breaker

```text
            record_success(): fails = 0, unhealthy_since = 0
        ┌────────────────────────────────────────────────────────┐
        ▼                                                        │
  ┌──────────┐  consecutive_fails ≥ max  ┌──────────┐  cooldown   │
  │ HEALTHY  │ ────────────────────────► │ TRIPPED  │ ─────────┐  │
  └──────────┘   CAS(0 → timestamp)      └──────────┘          ▼  │
        ▲                                              ┌───────────────┐
        └──────────── record_success() ────────────────│   HALF-OPEN   │
                                                       └───────────────┘
                                                        failure → re-trip
```

Only transport-level failures (connect timeout, `ECONNREFUSED`) penalize endpoint health; HTTP 4xx/5xx responses are valid application traffic.

---

## 9. ETP Pillar (`velda-etp`)

`velda-etp` provides a single audited transport layer for external backends shared by Routes, Containers, Plugins, and the AI Gateway:

- **Supported connectors**: KV/Cache (`valkey`, `redis`, `dragonfly`, `upstash`, `aws_elasticache`, `gcp_memorystore`, `memcached`), SQL/Analytics (`postgres`, `mysql`, `clickhouse`, `dynamodb`, `elasticsearch`), Streams/Storage (`kafka`, `nats`, `s3`), Observability (`loki`, `otlp`, `statsd`), Auth/Secrets (`oidc`, `keycloak`, `auth0`, `okta`, `cognito`, `entra_id`, `authelia`, `hydra`, `vault`, `aws_secrets_manager`), and Serverless/FaaS (`aws_lambda`, `cloudflare_workers`, `gcp_cloud_run`, `gcp_cloud_functions`, `azure_functions`, `deno_deploy`, `vercel_functions`, `http_faas`, etc.).
- **Security & Ownership**: secrets are sealed with `vseal:v1` (`velda-seal`) in Control Plane and unsealed strictly in RAM on `velda-edge`. Control Plane enforces strict hierarchical team ownership on ETP resources (invisible to unauthorized peers/subordinates, returning `404`), with one-time `connection_secret` reveal at creation.

---

## 10. Stateless Edge Container Pillar (`velda-container`)

`velda-container` executes untrusted `.wasm` serverless workers directly as HTTP route targets on edge cores:

- **Native x86-64 JIT (`engine/x86_64/`)**: compiles validated Wasm bytecode ahead of time into native machine code with deterministic fuel metering hardcoded at the runtime level.
- **Hardware Memory Defense (`sandbox/mmu.rs`, `sandbox/layout.rs`)**: virtual address space isolation with guard pages (`PROT_NONE`) and static bounds invariants preventing out-of-bounds memory escapes; traps always fail closed.
- **Stateless Per-Core Execution (`runtime/arena.rs`, `runtime/pool.rs`)**: per-core instance arenas reset dirty pages between requests so no state leaks across invocations.
- **Explicit Capabilities (`abi/`)**: sealed `ctx.env` variables and an explicit allowlist of ETP IDs callable via host ABI (`velda::connect(etp_id)`). Full metrics exported to Prometheus.

---

## 11. AI Gateway Pillar (`velda-ai`)

`velda-ai` runs as an isolated OpenAI-compatible streaming pillar on dedicated `ai` listeners (`HTTP/1.1`, `HTTP/2`, `HTTP/3`) without passing through the generic HTTP router:

- **Strict OpenAI Streaming Contract**: enforces `stream: true` on chat/completions, injects `stream_options.include_usage` when absent, and scans SSE frames in a single pass with zero hot-path JSON DOM parsing.
- **Dedicated AI Keys & Model Allowlists (`auth.rs`, `router.rs`)**: open-addressed SHA-256 key lookup table with per-key model allowlists and exact model-to-`LlmUpstream` mapping (no implicit cross-model fallback).
- **Per-Core Micro-Sliced Token Quota (`quota.rs`, `etp_store/`)**: 5-hour and 7-day token windows backed by a mandatory ETP ledger (`resp2` Valkey/Redis, `postgres`, `mysql`, `upstash`). Background tasks sync deltas asynchronously in batches and slice micro-quotas into per-core lanes (zero ETP I/O on the hot path; fail-closed on empty quota with bounded 5% overdraft tolerance).
- **Input & Output Guardrail (`guardrail/`)**: Aho-Corasick + verified secret/PII/prompt-injection detectors scanning request JSON inputs and streaming SSE deltas (`block` or `redact`).
- **2-Tier Prompt & Semantic Cache (`cache/`)**:
  - **L1 Exact / Normalized RAM Cache**: sharded `FxHashMap` with zero-alloc `extract_cache_query<'a>` normalization and CLOCK eviction.
  - **L2 Semantic Vector Cache**: SQ8 (`i8`, 1 B/dim) Structure-of-Arrays (SoA) slab scanned with 4× unrolled AVX2 `vpmovsxbw`/`vpmaddwd`, branchless CLOCK eviction (0 hardware `divq`), strict cross-namespace RAM budget, and size-specialized prefetch (`prefetcht1` for `≤ 256 KB`, `prefetchnta` for `> 256 KB`), persisted asynchronously via coalesced per-core write queues.
- See [`crates/velda-ai/README.md`](crates/velda-ai/README.md) and [`crates/velda-ai/BENCHMARK.md`](crates/velda-ai/BENCHMARK.md) for ASM & KVM linear-scaling measurements.

---

## 12. Crate Responsibilities (24 Workspace Crates)

| Crate | Responsibility |
|---|---|
| `velda-core` | Shared vocabulary: IDs, `Endpoint`, L4/L7 types, `Action`, errors, TSC/coarse clock, arena, header workspace, worker registry. |
| `velda-seal` | X25519 + `vseal:v1` cryptographic envelope sealing/unsealing for Control Plane → Data Plane secrets. |
| `velda-sync` | Config staging, validation, domain binary artifact compilation, LKG management. |
| `velda-ingress` | Multi-shard listener intake and declarative LKG listener reconciliation. |
| `velda-sock` | Linux socket mechanics (`SO_REUSEPORT`, TFO, BBR, GRO/GSO, splice). |
| `velda-xdp`, `velda-rdma` | AF_XDP kernel-bypass ingress and RoCEv2/InfiniBand RDMA transport. |
| `velda-tls` | Downstream/upstream TLS engines (`rustls`), ALPN, certificate state. |
| `velda-http1`, `velda-http2`, `velda-http3` | RFC 9112 / 9113 / 9114 protocol engines. |
| `velda-grpc` | gRPC length-prefixed framing, status codes, stream lifecycle; decoupled from HTTP crates. |
| `velda-router` | Protocol-isolated flat slash-block route matching and route catalog. |
| `velda-plugin` | 4-phase hook engine (`pre_route`, `pre_upstream`, `post_response`, `background`) and plugin implementations. |
| `velda-discovery` | Static/DNS backend topology discovery with LKG resilience. |
| `velda-upstream` | Logical backends, endpoint lifecycle, health tracking, circuit breakers, upstream catalog (100% protocol-blind). |
| `velda-lb` | Pure in-memory load-balancing algorithms. |
| `velda-connection-pool` | Generic sharded connection pools and RAII leases. |
| `velda-etp` | External Transport Protocol registry, pooled connectors, and invocation helpers. |
| `velda-container` | Stateless `.wasm` serverless runtime (native x86-64 JIT, MMU guard sandbox, per-core arena, ABI). |
| `velda-ai` | OpenAI-compatible AI Gateway engine (scanner, auth, micro-quota, ETP ledger store, guardrail, 2-tier SQ8 cache). |
| `velda-observability` | Sharded metrics, SPSC access log rings, and trace span rings. |
| `velda-edge` | Composition root: bootstrap, frontline/shadow workers, pipelines, `Runtime`, and atomic IPC reload. |
| `velda-bench-backend` | Synthetic backend server for benchmarking. |
| `control-plane/` | Go Clean Architecture Control Plane (team RBAC, change requests, releases, alerts, sealing). |
| `ui/` | React 19.3 operator & developer console. |

> [!NOTE]
> For connection churn mechanics and cold-upstream thrashing see [Connection Storms](docs/CONNECTION_STORMS_AND_UPSTREAM_THRASHING.md).
