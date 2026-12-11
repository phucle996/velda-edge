# velda-sync

`velda-sync` is an autonomous background daemon responsible for **acquiring, validating, compiling declarative configuration into domain-isolated binary artifacts (`*.bin`), and persisting a durable Last Known Good (LKG) state on the local node**.

> [!IMPORTANT]
> **Hot-Path Invariant**: `velda-sync` **is not on the request traffic path**. Its sole responsibility is pre-compiling raw configuration into optimized binary artifacts so `velda-edge` can load snapshots directly into RAM with zero CPU cycles spent parsing JSON during startup or hot reload.

---

## 1. Operating Modes & Configuration Providers

`velda-sync` acquires configurations via two pure capability providers:

- **Standalone Mode (`LocalFileProvider`)**: Reads raw configuration files from local disk (default: `/etc/velda/config/`, configurable via `VELDA_CONFIG_DIR`). Ideal for bare-metal, edge devices, or GitOps pipelines.
- **Control Plane Mode (`ControlPlaneProvider`)**: Polls desired configuration snapshots over stateless **HTTP/HTTPS with optional mTLS** (`GET /api/v1/sync/snapshot` sending `X-Velda-Config-Hash` / `If-None-Match` / `X-Velda-Revision`, receiving either `200 OK` empty / `304 Not Modified` when up-to-date, or `200 OK` with `X-Velda-Config-Hash` and a `zstd`/`gzip` compressed JSON bundle).
- **Autonomous Invariant**: The Control Plane is strictly a provider of *desired state*, never a runtime dependency. If network connectivity fails, `velda-sync` automatically falls back to the local staged LKG, ensuring `velda-edge` continues serving traffic uninterrupted.

### Environment Variables

| Variable | Default | Description |
|---|---|---|
| `VELDA_SYNC_MODE` | `standalone` | Mode: `standalone` or `control_plane` |
| `VELDA_CONFIG_DIR` | `/etc/velda/config` | Source configuration directory (Standalone Mode) |
| `VELDA_STORAGE_DIR` | `/var/lib/velda` | Durable LKG storage root (`config/` and `runtime/`) |
| `VELDA_SOCKET_PATH` | `/run/velda/edge.sock`| Unix Domain Socket path for reload signaling |
| `VELDA_POLL_INTERVAL_MS` | `1000` | Polling interval in milliseconds between reconciliation cycles |
| `VELDA_CONTROL_PLANE_ENDPOINT` | `https://localhost:8443/api/v1/sync/snapshot` | Control Plane HTTP/HTTPS snapshot endpoint (Control Plane Mode) |
| `VELDA_CONTROL_PLANE_TIMEOUT_MS` | `10000` | Network timeout for Control Plane operations (ms) |
| `VELDA_CA_CERT` | _(none)_ | Path to custom CA certificate for TLS verification |
| `VELDA_CLIENT_CERT` | _(none)_ | Path to client certificate for mTLS authentication |
| `VELDA_CLIENT_KEY` | _(none)_ | Path to client private key for mTLS authentication |
| `VELDA_CONTROL_PLANE_INSECURE_SKIP_VERIFY` | `false` | Skip TLS server verification (development only) |
| `VELDA_SYNC_LOG_LEVEL` | `info` | Logging verbosity (`trace`, `debug`, `info`, `warn`, `error`) |
| `VELDA_SYNC_LOG_FORMAT` | `compact` | Logging format: `compact` (console) or `json` (production) |

---

## 2. 3-Stage Synchronization Pipeline

The daemon executes a linear, 3-stage pipeline on every reconciliation cycle:

```text
 ┌────────────────────────────────────────────────────────────────────────┐
 │                              velda-sync                                │
 │                                                                        │
 │  [STAGE 1: PRE-SYNC]  (src/pre_sync/)                                  │
 │  • control_plane.rs: Stateless HTTP(S) + mTLS GET, zstd/gzip, SHA-256  │
 │  • local_file.rs:    Local filesystem configuration reader             │
 │  • mod.rs:           PreSyncStage, staging commit & offline fallback   │
 │                                    │                                   │
 │                                    ▼                                   │
 │  [STAGE 2: SYNC]      (src/sync/ + src/domain/)                        │
 │  • sync/mod.rs:            LKG hydration, delta detection & 3-phase    │
 │                            atomic reconcile()                          │
 │  • domain/{listener,upstream,route,tls,etp,plugin}:                    │
 │                            Pure parse, per-domain validate, VLDA .bin  │
 │  • sync/cross_validate.rs: Cross-domain invariants (streaming policy,  │
 │                            route↔listener, plugin↔upstream/ETP)        │
 │                                    │                                   │
 │                                    ▼                                   │
 │  [STAGE 3: POST-SYNC] (src/post_sync/)                                 │
 │  • mod.rs: Atomic LKG persistence (.tmp -> fsync -> rename) & loaders  │
 │  • ipc.rs: Unix Domain Socket reload notification to velda-edge        │
 └──────────────────────────────────┬─────────────────────────────────────┘
                                    │
                  IPC Notification  │ (Unix Domain Socket: /run/velda/edge.sock)
                  {                 │  changed_domains: ["upstreams"],
                    manifest_rev,   │  domain_revisions: { "upstreams": 43 },
                    bin_path,       │  domain_bins: { "upstreams": ".../upstreams.bin" }
                    changed_domains }  (Zero JSON payload sent via IPC)
                                    ▼
 ┌────────────────────────────────────────────────────────────────────────┐
 │                              velda-edge                                │
 │                                                                        │
 │  • Receive IPC ──► Inspect changed_domains                             │
 │  • Load only changed binary artifact via velda_sync::domain::*         │
 │  • Verify DomainHeader Magic (VLDA) & SHA-256 Checksum                 │
 │  • Atomic Swap ArcSwap<Snapshot> (Zero traffic interruption)           │
 └────────────────────────────────────────────────────────────────────────┘
```

### Stage 1: Pre-Sync (`src/pre_sync/`)
Prepares candidate configurations before reconciliation:
1. **Raw Data Acquisition**: Reads bytes from `LocalFileProvider` (`local_file.rs`) or polls the stateless Control Plane HTTP/HTTPS (+ mTLS) snapshot API via `ControlPlaneProvider` (`control_plane.rs`).
2. **Decompression & Integrity Check**: Decompresses `zstd` or `gzip` payloads (capped at `64 MiB`) and strictly verifies the 32-byte `X-Velda-Config-Hash` SHA-256 checksum.
3. **Candidate Buffering & LKG Fallback**: Keeps fetched domains in memory until validation passes, committing to `staging/` only after all domains succeed. If the remote Control Plane is unreachable on cold boot, falls back to existing staged LKG.
4. **Manifest Decode**: Deserializes candidate `manifest.json` and enforces `schema_version == 1`.

### Stage 2: Sync (`src/sync/` + `src/domain/`)
Central reconciliation engine (`SyncComposition`) backed by pure, I/O-free domain schemas (`src/domain/`):
1. **Hydrate & Delta Detection**: Hydrates revision/checksum state from existing LKG on boot; compares manifest and per-domain revision/SHA-256 hashes so unchanged domains are skipped.
2. **Single-Pass Parse & Per-Domain Validation (`src/domain/`)**: Decodes and normalizes each changed domain (`listener`, `upstream`, `route`, `tls`, `etp`, `plugin`).
3. **Cross-Domain Validation (`src/sync/cross_validate.rs`)**: Enforces cross-domain invariants (streaming policy, route-to-listener and route-to-plugin compatibility, plugin upstream/ETP references) before any disk writes occur.
4. **In-Memory Binary Compilation (`src/domain/`)**: Packs every changed domain into a `VLDA` binary artifact (`DomainHeader` + bincode) entirely in RAM.

### Stage 3: Post-Sync (`src/post_sync/`)
Publishes verified artifacts atomically:
1. **Atomic LKG Persistence (`src/post_sync/mod.rs`)**: Writes `.json` (audit), `.bin` (Data Plane runtime), `manifest.json`, and staged snapshot via `.tmp` → `fsync` → `rename`.
2. **Hot-Reload IPC Notification (`src/post_sync/ipc.rs`)**: Signals `velda-edge` over Unix Domain Socket with the changed domain paths and revisions.

---

## 3. Storage Layout & Filesystem Safety

Artifacts are persisted under `storage_dir` (default: `/var/lib/velda`):

```text
/var/lib/velda/
├── config/
│   ├── manifest.json  # Active manifest snapshot
│   ├── listeners.json # Canonical JSON for audit and diffing
│   ├── routes.json
│   ├── upstreams.json
│   ├── plugins.json
│   └── tls.json
└── runtime/
    ├── listeners.bin  # Compiled binary artifacts (DomainHeader + Bincode)
    ├── routes.bin     # Data Plane loads snapshots instantly into RAM
    ├── upstreams.bin
    ├── plugins.bin
    └── tls.bin
```

All disk writes adhere to the atomic sequence: **Write Hidden Temp (`.{file}.tmp.{pid}`) ──► `fsync` ──► Atomic `rename`**, guaranteeing that unexpected crashes or power loss can never produce corrupt state.

---

## 4. Performance & Benchmark Registry

For complete multi-stage benchmarks, latency percentiles, throughput measurements, and Big-O linearity analysis, see:
👉 **[benchmark.md](./BENCHMARK.md)**

| Subsystem | Latency / Metric | Complexity |
|---|---|:---:|
| **Reconciler Idle Loop** | **3.81 µs** (Fast Short-Circuit on Manifest Checksum) | $\mathbf{\mathcal{O}(1)}$ |
| **Data Plane Boot (Routes)** | **5.48 ms** (Binary unpack vs 9.83 ms JSON parse, 55.8% smaller) | $\mathcal{O}(N)$ |
| **Streaming SHA-256** | **1.54 GB/s** (Zero heap allocations) | $\mathcal{O}(N)$ |
| **Metrics Recording** | **12 ns** (Atomic in-memory, zero heap allocations) | $\mathbf{\mathcal{O}(1)}$ |
| **Non-blocking Logging** | **1.30 µs** caller latency (771,000 logs/s) | $\mathbf{\mathcal{O}(1)}$ |

