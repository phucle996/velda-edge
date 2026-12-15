# Velda Edge

<div align="center">

**High-Performance, Polyglot Edge Platform — Traffic · ETP · Container · AI Gateway**

[![Rust Edition](https://img.shields.io/badge/rust-edition%202024-orange.svg)](https://www.rust-lang.org/)
[![Go Version](https://img.shields.io/badge/go-1.27-blue.svg)](https://go.dev/)
[![React Version](https://img.shields.io/badge/react-19.3-cyan.svg)](https://react.dev/)
[![License](https://img.shields.io/badge/license-Apache--2.0-green.svg)](LICENSE)

[Architecture](ARCHITECTURE.md) • [Hourglass Model](docs/HOURGLASS_MODEL.md) • [Self-Hosting](docs/SELF_HOSTING.md) • [Pipe Strategies](docs/pipe/README.md) • [AI Gateway](crates/velda-ai/README.md) • [AI Benchmarks](crates/velda-ai/BENCHMARK.md) • [Containers](crates/velda-container/README.md) • [Editions & Releases](docs/EDITIONS_AND_RELEASES.md) • [Engineering Rules](AGENTS.md)

</div>

---

## Overview

**Velda Edge** is a performance-oriented, self-hostable edge platform built around **four isolated data-plane pillars**:

1. **Traffic**: L4/L7 reverse proxy (`HTTP/1.1`, `HTTP/2`, `HTTP/3 QUIC`, `gRPC`, `Raw TCP/UDP`, `AF_XDP`, `RDMA`), flat cache-resident routing, single-round load balancing, sharded connection pooling, TLS/mTLS, and a 4-phase plugin engine.
2. **ETP (External Transport Protocol)**: Unified, pooled transport registry for external stores, queues, databases, identity providers, and FaaS targets (`Valkey`/`Redis`, `PostgreSQL`, `MySQL`, `Upstash`, `Kafka`, `S3`, `Loki`, `OTLP`, `Vault`, etc.) with `vseal:v1` RAM-only secret unsealing and hierarchical team RBAC ownership.
3. **Container**: Stateless `.wasm` serverless edge workers executed via a native x86-64 JIT engine with hardware-guarded MMU memory isolation, per-core Arena page resets, sealed `ctx.env`, explicit ETP allowlists, and fail-closed trap semantics.
4. **AI Gateway**: Dedicated OpenAI-compatible streaming gateway (`HTTP/1.1`, `HTTP/2`, `HTTP/3`) with SHA-256 AI Keys, per-core micro-sliced 5h/7d token quota backed by an ETP ledger, input/output Guardrail scanning, and a 2-Tier Prompt & SQ8 AVX2 Semantic Cache.

Instead of parsing JSON, guessing protocols, or walking dynamic filter chains on every request, Velda Edge compiles all declarative configuration into domain-isolated binary **Last Known Good (LKG)** artifacts loaded into an **in-memory runtime snapshot** published via wait-free atomic swaps (`ArcSwap`). The request hot path reads only RAM.

| Tier | Technology | Role |
|---|---|---|
| **Data Plane** (`crates/`) | Rust 1.98, Edition 2024 | Serves Traffic, ETP, Container, and AI workloads autonomously from local LKG artifacts. |
| **Control Plane** (`control-plane/`) | Go 1.27, PostgreSQL (`pgx/v5`) / SQLite | Validates, versions, seals (`vseal:v1`), and publishes immutable releases with team RBAC, change requests, and alerts. |
| **Console** (`ui/`) | React 19.3, TypeScript, Vite 8, Tailwind v4 | Operator & developer console (listeners, routes, upstreams, containers CD, ETPs, AI Gateway, observability, alerts). |

---

## Key Capabilities

- **Hourglass Architecture & Flat Workflows**: pre-bound ingress (top cone) → razor-thin in-memory route lookup (waist) → autonomous protocol-specialized upstreams (bottom cone). See [Hourglass Model](docs/HOURGLASS_MODEL.md).
- **Zero-IO Hot Path**: zero JSON config parsing, zero disk I/O, zero Control Plane RPCs, and zero config compilation while serving requests.
- **Strict Protocol & Pillar Isolation**: listeners declare their protocol (`raw`, `http`, `grpc`, `etp`, `ai`) with disjoint pipelines and zero dynamic sniffing.
- **Upstream vs Protocol Boundary**: `velda-upstream` decides *when and who* (endpoint selection, health, circuit breaking, pool leases); protocol crates decide *how* (sockets, kernel flags, handshakes, framing). See [ARCHITECTURE.md §8](ARCHITECTURE.md).
- **Frontline + Shadow Workers per Core**: every CPU core runs a traffic worker (`velda-worker-{k}`) and a `SCHED_IDLE` shadow companion (`velda-shadow-{k}`) owning pre-warming, ETP/quota sync, and telemetry shipping.
- **Zero-Trust 3-Tier Sealing (`velda-seal`)**: Control Plane seals Data Plane secrets with `dp-seal.pub` (`X25519` + `vseal:v1`); `velda-edge` unseals strictly in RAM with `dp-seal.key`.
- **Per-Core Observability & Alerting**: lock-free sharded metrics, 256-byte access logs, and 64-byte trace spans over per-core SPSC rings exported via Prometheus, OTLP, Loki, Kafka, or StatsD.
- **Lock-Free Atomic Reloads**: new snapshots swap atomically via `ArcSwap`; in-flight requests drain cleanly on the previous generation.

---

## Monorepo Layout

```text
velda-edge/
├── crates/                  # Rust Data Plane (24 workspace crates)
│   ├── velda-core           # Shared vocabulary: IDs, Endpoint, L4/L7 types, TSC/coarse clock, arena, headers
│   ├── velda-seal           # X25519 + vseal:v1 secret sealing/unsealing envelope
│   ├── velda-sync           # Control Plane sync client, schema validation, binary LKG artifacts
│   ├── velda-ingress        # Multi-shard listener intake and atomic listener reconciliation
│   ├── velda-sock           # Linux socket mechanics (SO_REUSEPORT, TFO, BBR, GRO/GSO, splice)
│   ├── velda-xdp            # AF_XDP kernel-bypass ingress
│   ├── velda-rdma           # RoCEv2 / InfiniBand transport
│   ├── velda-tls            # TLS server/client engines (rustls), ALPN, certificate state
│   ├── velda-http1/2/3      # HTTP/1.1, HTTP/2, and HTTP/3 (QUIC) protocol engines
│   ├── velda-grpc           # gRPC framing, status codes, and stream lifecycle
│   ├── velda-router         # Protocol-isolated flat slash-block route matching and catalog
│   ├── velda-plugin         # 4-phase plugin engine (pre_route, pre_upstream, post_response, background)
│   ├── velda-discovery      # Static/DNS backend topology discovery with LKG resilience
│   ├── velda-upstream       # Protocol-blind endpoint lifecycle, health, and circuit breakers
│   ├── velda-lb             # Load-balancing algorithms (RR, WRR, LeastConn, P2C, Maglev, RingHash, Hash)
│   ├── velda-connection-pool# Sharded, protocol-agnostic connection pools and RAII leases
│   ├── velda-etp            # External Transport Protocol registry, pooled connectors, and invocations
│   ├── velda-container      # Stateless .wasm edge runtime (native x86-64 JIT, MMU sandbox, per-core arena)
│   ├── velda-ai             # AI Gateway engine (OpenAI scanner, AI keys, micro-quota, guardrail, 2-tier cache)
│   ├── velda-observability  # Sharded metrics, SPSC access logs, and trace span rings
│   ├── velda-edge           # Composition root: bootstrap, workers, pipelines, runtime, reload
│   └── velda-bench-backend  # Synthetic backend server for benchmarking
├── control-plane/           # Go Clean Architecture control plane (PostgreSQL / SQLite)
├── ui/                      # React 19.3 operator & developer console
├── deploy/                  # systemd units, Docker overrides, and velda-ctl.sh lifecycle CLI
├── example/                 # Declarative configuration examples
├── docs/                    # Architecture specs, self-hosting guide, and pipe strategy docs
└── AGENTS.md  ARCHITECTURE.md  CONTRIBUTING.md  SECURITY.md
```

---

## Request Dispatch Across the 4 Pillars

```text
Downstream wire (velda-ingress / velda-sock / velda-xdp / velda-tls)
  │
  ├── [Traffic: http / grpc / raw]
  │     └── decode → enrich headers once → pre_route → Router (dense u16)
  │           ├── Upstream target  → pre_upstream → velda-upstream/lb/pool → pipe → post_response → encode
  │           ├── Container target → velda-container (x86-64 JIT + MMU sandbox + ETP allowlist) → encode
  │           └── ETP target       → velda-etp (pooled connector) → encode
  │
  ├── [ETP Listener: etp]
  │     └── dedicated ETP ingress router → velda-etp transport pool
  │
  └── [AI Gateway Listener: ai] (HTTP/1.1, HTTP/2, HTTP/3)
        └── OpenAI path & body scan → SHA-256 AI Key → Guardrail (input) → Micro-Quota (per-core + ETP ledger)
              ├── 2-Tier Cache HIT (L1 Exact RAM / L2 SQ8 AVX2 Semantic) → instant SSE replay
              └── Cache MISS → LLM upstream pool → streaming SSE + Guardrail (output) + token accounting
```

Full architectural specification: [ARCHITECTURE.md](ARCHITECTURE.md).

---

## Quick Start

### Prerequisites
- **Rust** `1.98` (pinned by `rust-toolchain.toml`)
- **Go** `1.27+`
- **Node.js** `22+`
- **Docker & Docker Compose** (optional, full stack)

### Run the Data Plane

```bash
cargo build --release --workspace
VELDA_STORAGE_DIR=./storage cargo run --release -p velda-edge
```

Ready-made declarative configs live in [`example/`](example/README.md).

### Run the Full Stack (Docker Compose)

```bash
cp deploy/docker/.env.example .env   # set VELDA_CP_ADMIN_PASSWORD
docker compose up -d --build         # single-node SQLite stack
# PostgreSQL HA stack:
docker compose -f docker-compose.yml -f deploy/docker/docker-compose.ha.yml up -d --build
```

Default endpoints: Control Plane & Console `http://127.0.0.1:8080`, Sync `http://127.0.0.1:8443`, Edge ingress `:8081` / `:8444`.

### Install as systemd Services (Bare Metal / VM)

Use [`deploy/velda-ctl.sh`](deploy/velda-ctl.sh) with hardened units in [`deploy/systemd/`](deploy/systemd/):

```bash
./deploy/velda-ctl.sh build
sudo ./deploy/velda-ctl.sh install --role all
sudo ./deploy/velda-ctl.sh backup --out /var/backups/velda --encrypt
```

See the complete single-node, multi-node HA, 3-tier keygen, and backup/restore guide in **[Self-Hosting & Operations](docs/SELF_HOSTING.md)** (and CPU-targeted builds in [Editions & Releases](docs/EDITIONS_AND_RELEASES.md)).

---

## Verification

```bash
# Rust Data Plane
cargo fmt --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace

# Go Control Plane
cd control-plane && go vet ./... && go test ./... && go build -o /dev/null ./cmd && cd ..

# React Console
cd ui && npm run build && cd ..
```

---

## License

Velda Edge is licensed under the **Apache License, Version 2.0** ([LICENSE](LICENSE) or http://www.apache.org/licenses/LICENSE-2.0).
