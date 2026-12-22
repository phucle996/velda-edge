# Velda Edge

<div align="center">

**Autonomous, High-Performance Self-Hosted Edge Platform — Traffic · ETP · Wasm Containers · AI Gateway**

[![Rust Edition](https://img.shields.io/badge/rust-edition%202024-orange.svg)](https://www.rust-lang.org/)
[![Go Version](https://img.shields.io/badge/go-1.27-blue.svg)](https://go.dev/)
[![React Version](https://img.shields.io/badge/react-19.3-cyan.svg)](https://react.dev/)
[![License](https://img.shields.io/badge/license-Apache--2.0-green.svg)](LICENSE)

[Quick Start](#quick-start) • [Measured Footprint](#measured-footprint--benchmarks) • [Architecture](ARCHITECTURE.md) • [Self-Hosting](docs/SELF_HOSTING.md) • [CPU Editions](docs/EDITIONS_AND_RELEASES.md) • [AI Benchmarks](crates/velda-ai/BENCHMARK.md)

</div>

---

**Velda Edge** consolidates L4/L7 reverse proxying (`HTTP/1.1`, `HTTP/2`, `HTTP/3`, `gRPC`, `TCP/UDP`), pooled external connectors (**ETP**), stateless **Wasm** edge functions, and an OpenAI-compatible **AI Gateway** into one self-hostable platform with a built-in GitOps Control Plane and Web Console.

Instead of parsing JSON, guessing protocols, or calling a database on the request hot path, Velda compiles every release into domain-isolated binary **Last Known Good (LKG)** snapshots and swaps them atomically in RAM (`ArcSwap`). Edge nodes keep serving autonomously even if the Control Plane goes offline.

---

## Measured Footprint & Benchmarks

All numbers below are directly measured on Linux KVM (`4 vCPU`, release `x86-64`):

| Metric | Measured Result | Reference |
|---|---|---|
| **Full-Stack Live RAM** (Control Plane + Console + 4-core Edge + Sync) | **~32.1 MiB** (`velda-edge` 24.0 MiB + `velda-cp` 8.1 MiB) | 2 distroless containers on KVM |
| **Distroless Image Size** (`amd64-v2`) | `velda-edge`: **81.6 MB** · `velda-control-plane`: **106 MB** | Zero `apt`, zero `curl`, non-root `65532` |
| **Config Hot-Reload Latency** | **< 1 ms** atomic snapshot swap (`47 ms` full LKG compile) | Zero dropped in-flight connections |
| **AI Gateway Throughput** (Guardrail + Quota + L1/L2 SQ8 AVX2 Cache) | **56.5k RPS**, `0` allocs / `0` spills, **46–64 MiB RSS** | [crates/velda-ai/BENCHMARK.md](crates/velda-ai/BENCHMARK.md) |

---

## Quick Start

### 1. Docker Compose (2 Distroless Containers, 60-Second Tryout)

Pre-built multi-arch distroless images (`linux/amd64` + `linux/arm64`) are published to GHCR on every release. The first-time initializer runs an ephemeral `velda-init` container (`--rm`) to generate the 3-tier keyset and mint a least-privilege `releases:sync` token through the Control Plane API, leaving only **2 containers** running (`velda-cp` and `velda-edge`):

```bash
./deploy/docker/init.sh   # first boot (auto-removes ephemeral init container)
docker compose up -d      # subsequent starts
```

Open the Console at `http://127.0.0.1:8080` (default dev credentials: `admin` / `velda-dev-admin-change-me`; for production, copy [`deploy/docker/.env.example`](deploy/docker/.env.example) to `.env` and set a strong `VELDA_CP_ADMIN_PASSWORD`).

Default ports: Console & Admin API `:8080`, Sync Plane `:8443`, Edge Ingress `:8081` / `:8444`.

#### Select a CPU-Optimized Docker Edition

| Edition | Image Tag (`VELDA_IMAGE_TAG`) | Target Hardware |
|---|---|---|
| **Default (Multi-Arch)** | `latest` / `0.1.0` | Auto-selects `amd64-v2` (portable x86-64) or `arm64` (Graviton / Ampere / Apple Silicon) |
| **Portable x86-64 (`v2`)** | `latest-amd64-v2` | Legacy VPS, QEMU `qemu64` (SSE4.2, Popcnt) |
| **Cloud Performance (`v3`)** | `latest-amd64-v3` | AWS / GCP / Azure / Hetzner modern x86-64 (AVX2, FMA, BMI1/2) |
| **Bare-Metal AVX-512 (`v4`)** | `latest-amd64-v4` | Xeon Scalable / AMD EPYC Zen 4+ (AVX-512) |
| **ARM64 (`arm64`)** | `latest-arm64` | AWS Graviton, Ampere Altra, Apple Silicon (NEON) |

```bash
# Run the AVX2/BMI2 Cloud Performance edition
VELDA_IMAGE_TAG=latest-amd64-v3 ./deploy/docker/init.sh

# PostgreSQL HA stack
docker compose -f docker-compose.yml -f deploy/docker/docker-compose.ha.yml up -d

# Build from local source instead of pulling GHCR
docker compose -f docker-compose.yml -f deploy/docker/docker-compose.build.yml build
```

### 2. Linux Packages (`.deb` / `.rpm`) & Bare Metal (`systemd`)

Every GitHub Release publishes **`.deb`** (Ubuntu/Debian), **`.rpm`** (Fedora/RHEL/Rocky/Alma), and stripped **`.tar.gz`** tarballs per CPU microarchitecture (`amd64-v2`, `amd64-v3`, `amd64-v4`, `arm64`) with `SHA256SUMS`:

```bash
# Ubuntu / Debian (example: Cloud Performance x86-64-v3)
curl -LO https://github.com/phucle996/velda-edge/releases/download/v0.1.0/velda-edge_0.1.0_amd64-v3.deb
curl -LO https://github.com/phucle996/velda-edge/releases/download/v0.1.0/velda-control-plane_0.1.0_amd64-v3.deb
sudo dpkg -i velda-edge_0.1.0_amd64-v3.deb velda-control-plane_0.1.0_amd64-v3.deb

# Fedora / RHEL / Rocky / Alma
curl -LO https://github.com/phucle996/velda-edge/releases/download/v0.1.0/velda-edge-0.1.0-1.x86_64-v3.rpm
curl -LO https://github.com/phucle996/velda-edge/releases/download/v0.1.0/velda-control-plane-0.1.0-1.x86_64-v3.rpm
sudo dnf install -y ./velda-edge-0.1.0-1.x86_64-v3.rpm ./velda-control-plane-0.1.0-1.x86_64-v3.rpm
```

See [Editions & Releases](docs/EDITIONS_AND_RELEASES.md) for CPU detection and [Self-Hosting & Operations](docs/SELF_HOSTING.md) for single-host, multi-node HA, and encrypted backup/restore via [`deploy/velda-ctl.sh`](deploy/velda-ctl.sh):

```bash
./deploy/velda-ctl.sh build
sudo ./deploy/velda-ctl.sh install --role all
sudo ./deploy/velda-ctl.sh backup --out /var/backups/velda --encrypt
```

### 3. Run the Data Plane Locally from Source

Requires **Rust** `1.98` (pinned by `rust-toolchain.toml`), **Go** `1.27+`, and **Node.js** `22+`:

```bash
cargo build --release --workspace
VELDA_STORAGE_DIR=./storage cargo run --release -p velda-edge
```

Ready-made examples live in [`example/`](example/README.md): declarative schemas ([`example/schema/`](example/schema/README.md)), serverless `.wasm` + ETP workers ([`example/container/`](example/container/README.md)), a [Pulse](https://github.com/phucle996/pulse) reverse-proxy gateway ([`example/reverse-proxy/`](example/reverse-proxy/README.md)), and an OpenAI-compatible AI Gateway ([`example/ai-gateway/`](example/ai-gateway/README.md)).

---

## Four Isolated Data-Plane Pillars

| Pillar | What It Handles | Details |
|---|---|---|
| **Traffic** | L4/L7 reverse proxy (`HTTP/1.1`, `HTTP/2`, `HTTP/3 QUIC`, `gRPC`, `Raw TCP/UDP`, `AF_XDP`, `RDMA`), flat cache-resident routing, sharded connection pools, TLS/mTLS, and a 4-phase plugin engine. | [Pipe Strategies](docs/pipe/README.md) |
| **ETP** | Unified pooled connector registry (`Valkey`/`Redis`, `PostgreSQL`, `MySQL`, `Upstash`, `Kafka`, `S3`, `Loki`, `OTLP`, `Vault`, FaaS) with `vseal:v1` RAM-only unsealing and team RBAC ownership. | [Architecture](ARCHITECTURE.md) |
| **Container** | Stateless `.wasm` edge workers executed via a native x86-64 JIT engine (portable VM fallback on ARM64) with MMU guard-page isolation, per-core Arena resets, sealed `ctx.env`, and explicit ETP allowlists. | [Containers](crates/velda-container/README.md) |
| **AI Gateway** | Dedicated OpenAI-compatible streaming gateway (`HTTP/1.1`, `HTTP/2`, `HTTP/3`) with SHA-256 AI Keys, per-core micro-sliced token quota + ETP ledger, input/output Guardrail scanning, and 2-Tier Prompt & SQ8 AVX2 Semantic Cache. | [AI Gateway](crates/velda-ai/README.md) |

---

## Core Architectural Invariants

- **Hourglass Architecture & Zero-IO Hot Path**: pre-bound ingress $\to$ razor-thin in-memory route lookup $\to$ protocol-specialized upstreams. Zero JSON parsing, disk I/O, or Control Plane RPCs while serving requests. See [Hourglass Model](docs/HOURGLASS_MODEL.md).
- **Frontline + Shadow Workers per Core**: every core runs a dedicated traffic worker (`velda-worker-{k}`) paired with a `SCHED_IDLE` shadow companion (`velda-shadow-{k}`) owning pre-warming, ETP/quota sync, and telemetry export.
- **Zero-Trust 3-Tier Sealing (`velda-seal`)**: Control Plane seals Data Plane secrets with `dp-seal.pub` (`X25519` + `vseal:v1`); `velda-edge` unseals strictly in RAM with `dp-seal.key` and never shares private keys across planes.
- **GitOps ChangeOps & Autonomous LKG**: all config edits go through staged commits, diffing, approval, and immutable versioned releases. Data Plane nodes serve from local compiled `.bin` artifacts even when Control Plane is unreachable.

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

---

## Repository Layout

| Directory | Stack | Role |
|---|---|---|
| `crates/` | Rust 1.98, Edition 2024 (24 crates) | Data Plane (`velda-edge`), Sync daemon (`velda-sync`), Wasm CLI (`velda-container`), protocol engines, plugins, ETP, AI Gateway. |
| `control-plane/` | Go 1.27, PostgreSQL (`pgx/v5`) / SQLite | Validates, versions, seals (`vseal:v1`), and publishes immutable releases with team RBAC, ChangeOps PRs, and alerts. |
| `ui/` | React 19.3, TypeScript, Vite, Tailwind v4 | Operator & developer console embedded directly into `velda-cp`. |
| `deploy/` | Docker Compose, `systemd`, `velda-ctl.sh` | Turnkey 2-container Docker bootstrap (`init.sh`), HA Postgres override, and bare-metal lifecycle CLI. |
| `docs/` & `example/` | Specs, Schemas & Workers | [ARCHITECTURE.md](ARCHITECTURE.md), [HOURGLASS_MODEL.md](docs/HOURGLASS_MODEL.md), [SELF_HOSTING.md](docs/SELF_HOSTING.md), [EDITIONS_AND_RELEASES.md](docs/EDITIONS_AND_RELEASES.md), [example/](example/README.md), [AGENTS.md](AGENTS.md). |

---

## Verification

```bash
# Rust Data Plane
cargo fmt --check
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
