# velda-ai Benchmarks & Micro-Architectural Audit

All metrics below are directly measured from `x86-64-v3` release assembly (`rustc 1.98.0`, `-C target-cpu=x86-64-v3`) and isolated dual-VM KVM runs (`velda-gw` 4 vCPU vs `velda-obs` 4 vCPU).

---

## 1. Release x86-64-v3 Assembly Audit (`cbf30f70`)

Emitted via:
```bash
RUSTFLAGS="-C target-cpu=x86-64-v3" cargo rustc -p velda-ai --lib --release -- --emit asm
RUSTFLAGS="-C target-cpu=x86-64-v3" cargo rustc -p velda-edge --lib --release -- --emit asm
```

| Subsystem / Function | Hardware Criterion | Measured Result | Verdict |
| :--- | :--- | :--- | :---: |
| AI pipelines (`http1`, `http2`, `http3`) | Hot-path clock (`fast_now` / `fast_elapsed_ns`) | `rdtsc` + BMI2 `mulxq` + `shldq $32`; `/ 1_000_000` lowered to magic `mulxq` + `shrq $18`; **0 `clock_gettime`** | **PASS** |
| `dot_i8_avx2` (`cache/simd.rs`) | SIMD vectorization & spills | 66 insns, 4× unrolled `vpmovsxbw`/`vpmaddwd`, **0 spills**, **0 allocs**, **0 panics** | **PASS** |
| `dot_f32_avx2_fma` (`cache/simd.rs`) | SIMD vectorization & spills | 54 insns, **0 spills**, **0 allocs**, **0 panics** | **PASS** |
| `AiPromptCache::search_l2` | Prefetch specialization & loop bounds | Separate `prefetcht1` (`≤ 256 KB`) & `prefetchnta` (`> 256 KB`) paths, **0 `slice_index_fail`** | **PASS** |
| `L2Bucket::insert_or_evict` / `enforce_budget` / `hydrate_l2_namespace` | CLOCK eviction wrap-around | **0 hardware `divq`/`divl`** (lowered to `14` / `10` / `8` `cmov` insns) | **PASS** |
| `handle_ai_h3_request` (`pipeline/ai/http3.rs`) | Per-poll stack frame & guard probes | `2,824 B` frame, **0 stack guard probes** (reduced from `13,464 B` / 3 probes) | **PASS** |
| `forward_to_llm_h1` / `forward_h2_to_h1` / `forward_h3_to_h1` | Async future state size | `2,432 B` / `2,528 B` / `2,576 B` (reduced from `17,192+ B` after removing `[0u8; 16384]` across `.await`) | **PASS** |

---

## 2. Dual-VM KVM Linear Scaling Sweeps (`tc prio + netem` `dc-lan-10g`)

### Environment & Shaped Fabric Baseline
- **Topology**: `velda-gw` (`4 vCPU`, `velda-edge` release `x86-64-v3`) ↔ `velda-obs` (`4 vCPU`, Rust keep-alive load driver + mock OpenAI SSE / 1536-dim Embeddings / RESP2 store).
- **Network Shaping (`enp1s0` on both VMs)**: `tc prio` (SSH port 22 excluded on band `1:1`) + `netem delay 249us ± 49us distribution normal rate 10Gbit` on band `1:2`.
- **Measured Fabric RTT (`ping -c 50 -i 0.01`)**: `min / avg / max / mdev = 0.551 / 0.906 / 1.664 / 0.219 ms`, `0% loss`.
- **Active AI Features**: SHA-256 AI Key auth + Guardrail (`secrets + PII + prompt injection + blocked terms`, input & output) + ETP Quota + 2-Tier Cache (L1 RAM + L2 SQ8 `1536-dim`).
- **Telemetry**: 2 s warmup + 8 s timed window per step; `sudo perf stat -p <pid> -e cycles:u,cycles:k,instructions:u` + `/proc/<pid>/status` (`VmRSS`) + `/proc/stat` (`%st`). Zero request errors (`errors = 0`) across every sweep point.

### Sweep 1 — Linear Concurrency (`C = 50 → 300`, step `+50`, Full AI Mix: `20% L1 / 20% L2 1536-dim / 60% SSE Miss`)

| Concurrency | RPS | P50 (ms) | P99 (ms) | `cycles:u / req` | `cycles:k / req` | `IPC:u` | `VmRSS` (MB) | `%st` |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 29,320 | 1.75 | 3.15 | 73,515 | 80,355 | 1.60 | 45.89 | 9.50% |
| 100 | 47,945 | 2.13 | 4.35 | 50,685* | 70,098 | 1.45 | 46.80 | 12.01% |
| 150 | 50,567 | 2.90 | 6.63 | 65,686* | 84,275 | 1.62 | 49.16 | 12.80% |
| 200 | 56,531 | 3.50 | 7.40 | 69,177 | 84,237 | 1.68 | 63.62 | 13.15% |
| 250 | 56,077 | 4.36 | 9.83 | 70,176 | 91,566 | 1.66 | 61.55 | 14.38% |
| 300 | 56,284 | 5.36 | 10.56 | 70,666 | 96,724 | 1.65 | 63.57 | 14.36% |

- Saturated plateau across `C = 200..300` (`56.1k–56.5k RPS`) with flat `cycles:u/req` (`69.2k–70.7k`, zero lock thrashing), linear Little's Law latency (`+14.48 µs/conn`, $R^2 = 0.9828$), and `+17.68 MB` total RSS growth across `+250` concurrent connections.

### Sweep 2 — Linear Payload Size (`S = 1 → 6 KB`, step `+1 KB`, `C = 64`, Guardrail + Scanner + `extract_cache_query` + L1 Hit)

| Payload (`S`) | RPS | P50 (ms) | P99 (ms) | `cycles:u / req` | `Δ cycles / +1 KB` | `IPC:u` | `VmRSS` (MB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 KB | 63,926 | 0.96 | 1.75 | 32,987 | — | 1.74 | 32.26 |
| 2 KB | 53,108 | 1.13 | 2.48 | 49,126 | +16,140 | 2.05 | 32.58 |
| 3 KB | 48,691 | 1.22 | 2.93 | 65,376 | +16,250 | 2.21 | 32.74 |
| 4 KB | 47,690 | 1.25 | 2.94 | 81,898 | +16,522 | 2.27 | 33.61 |
| 5 KB | 45,250 | 1.31 | 3.13 | 98,347 | +16,449 | 2.33 | 34.22 |
| 6 KB | 42,810 | 1.37 | 3.57 | 114,761 | +16,414 | 2.36 | 34.45 |

- Linear regression: $\text{cycles}_u(S) = 16{,}443 + 15.989 \cdot S$ (**$R^2 = 0.999984$**, `16,373 cycles/KB`, `±1.1%` step variance), confirming strict $O(S)$ execution with no hidden quadratic regex/scanner or copy traps.

### Sweep 3 — Linear L2 Semantic Vector Slab (`K = 32 → 256` × `1536-dim` SQ8, step `+32`, `C = 32`, `100% L2 Hit`)

| Vectors (`K`) | Slab Size | Prefetch Path | RPS | P50 (ms) | P99 (ms) | `cycles:u / req` | `Δ cycles / +32` | `IPC:u` | `VmRSS` (MB) |
| ---: | ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 | 49 KB | `prefetcht1` | 16,747 | 1.84 | 3.10 | 208,968 | — | 2.05 | 44.16 |
| 64 | 98 KB | `prefetcht1` | 16,707 | 1.85 | 3.11 | 220,271 | +11,304 | 2.04 | 44.43 |
| 96 | 147 KB | `prefetcht1` | 16,782 | 1.84 | 3.09 | 230,213 | +9,941 | 2.05 | 44.95 |
| 128 | 197 KB | `prefetcht1` | 16,428 | 1.88 | 3.19 | 244,405 | +14,193 | 2.02 | 45.14 |
| 160 | 246 KB | `prefetcht1` | 16,312 | 1.89 | 3.25 | 255,457 | +11,052 | 2.01 | 45.25 |
| 192 | 295 KB | `prefetchnta` | 16,141 | 1.90 | 3.27 | 274,704 | +19,247 | 1.95 | 45.05 |
| 224 | 344 KB | `prefetchnta` | 15,884 | 1.93 | 3.40 | 289,458 | +14,754 | 1.92 | 45.73 |
| 256 | 393 KB | `prefetchnta` | 15,788 | 1.94 | 3.44 | 302,682 | +13,225 | 1.91 | 45.87 |

- L2-resident regime (`K ≤ 160`, `≤ 256 KB`, `prefetcht1`): **`366.0 cycles/vector`** (`0.238 cycles/dim`, **$R^2 = 0.9973$**).
- L3-streaming regime (`K ≥ 192`, `> 256 KB`, `prefetchnta`): **`437.2 cycles/vector`** (`0.285 cycles/dim`, **$R^2 = 0.9990$**).
- Scaling `K` by `8×` (`32 → 256` vectors) crosses the `256 KB` L2 boundary cleanly with only `-5.7%` RPS change, `+0.34 ms` P99, and `+1.71 MB` RSS.

### Sources of Measurement Variance / Error
- **Hypervisor CPU Steal (`%st` = `6.7%–14.4%`)**: Both 4-vCPU KVM guests shared one physical host under saturation; absolute RPS is affected by `%st`, whereas hardware vPMU `cycles:u / req` is unaffected by hypervisor scheduling steal.
- **Sweep 1 `C = 100, 150` L1 overlap (`*`)**: Keeping `velda-edge` alive across Sweep 1 to measure cumulative `VmRSS` caused a subset of nonces to hit L1 entries promoted during `C = 50`; `C = 200..300` matched exact `20.0% L1 / 20.0% L2 / 60.0% Bypass`.
