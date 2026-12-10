# `custom_container` — Benchmark Report

---

## 1. Testbed & Core Pinning

Measured on a pinned-core single-host setup (`oha -c 64 -z 5s`, HTTP/1.1 keep-alive):
- **`velda-edge`**: pinned to cores `0, 1`
- **Upstream HTTP backend**: pinned to cores `2, 3`
- **`oha` load generator**: pinned to cores `4, 5`

---

## 2. Measured End-to-End Throughput & Latency

| Scenario | Throughput (req/s) | p99 Latency | Errors | Notes |
| :--- | :---: | :---: | :---: | :--- |
| **Baseline (no plugins)** | `179,630.6` | `0.62 ms` | `0` | Direct HTTP/1.1 proxy baseline |
| **Rust Wasm AOT (`ref_mut`, 1 phase)** | `167,491.3` | `0.63 ms` | `0` | Single-core hot slot, `+0.01 ms` p99 delta (~6.8% throughput overhead) |
| **WebDAV `PROPFIND` + XML Inspector** | `148,801.2` | `0.70 ms` | `0` | `header.clone_mut(16384)` + `body.clone(65536)` + Differential Overwrite |
| **4× Wasm Calls / Req (3× Rust + 1× WAT)** | `143,903.1` | `0.71 ms` | `0` | Chained across `pre_route`, `pre_upstream`, `post_response` in FIFO order |

---

## 3. Cold-Path AOT Compilation Latency

- `velda-sync` pull-on-miss (`/api/v1/sync/artifacts/:sha256`) → Zstd decompress → SHA-256 verify → import allowlist & `VLDM` validation → Cranelift AOT compile → atomic `.cwasm` persist: **`35 ms`** end-to-end for a Rust `PROPFIND` inspector module.
- Subsequent `velda-edge` reloads deserialize `.cwasm` directly without invoking Cranelift.
