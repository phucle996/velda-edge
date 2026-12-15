# velda-ai

Dedicated OpenAI-compatible AI Gateway engine for **Velda Edge**, executing on isolated `ai` listeners (`HTTP/1.1`, `HTTP/2`, `HTTP/3`) with zero hot-path JSON DOM parsing and zero hot-path external store I/O.

## Module Layout

| Module | Responsibility |
|---|---|
| `auth.rs` | Open-addressed SHA-256 AI key lookup table, expiry checks, per-key model allowlists, and inflight/token limits. |
| `router.rs` | Exact model-to-`LlmUpstream` routing table and KV-cache affinity prefix hashing (no implicit cross-model fallback). |
| `scanner.rs` | Single-pass zero-DOM OpenAI request scanner (`model`, `stream`, `prefix_hash`), `stream_options.include_usage` injector, and streaming SSE usage extractor. |
| `quota.rs` | Per-core micro-sliced 5-hour / 7-day token quota ledger (fail-closed on empty micro-quota, bounded 5% overdraft cap, async background refill). |
| `etp_store/` | Dedicated async ETP ledger & semantic-cache persistence drivers — 1 wire protocol per file (`resp2.rs` for Valkey/Redis/Dragonfly, `postgres.rs`, `mysql.rs`, `upstash.rs`). |
| `guardrail/` | Input JSON and streaming SSE delta guardrails (`mod.rs`, `detectors.rs`, `sse.rs`) for secrets, PII, prompt injection, and blocked terms (`block` or `redact`). |
| `cache/` | 2-Tier Prompt & Semantic Cache: L1 exact/normalized RAM cache (`query.rs`), SQ8 (`i8`) SoA L2 semantic vector slab (`mod.rs`), 4× unrolled AVX2 `vpmovsxbw`/`vpmaddwd` + `prefetcht1`/`prefetchnta` (`simd.rs`), `VSC2` binary codec (`codec.rs`), and per-core coalescing write queue. |
| `metrics.rs` | Cacheline-aligned sharded counters and TTFT/TPOT histograms exported via `velda-plugin` Prometheus/OTLP exporters. |
| `error.rs` | Canonical OpenAI-formatted JSON error responses (`401`, `403`, `404`, `413`, `429`, `502`, `503`, `504`). |

## Hot-Path Invariants

- **Pure Clock Discipline**: `velda-ai` never calls `Instant::now()` or `SystemTime::now()`; callers pass `velda_core::clock::coarse_sec()` for TTL/expiry and measure TTFT/TPOT via `velda_core::clock::fast_now()` / `fast_elapsed_ns()`.
- **Streaming-First Contract**: chat/completion endpoints require `stream: true` and track usage directly from SSE chunks.
- **Zero-Alloc Normalization & Zero-Div Eviction**: `extract_cache_query<'a>` operates in-place over borrowed slices; L2 CLOCK eviction uses branchless wrap-around (`0` hardware `divq`); L2 SIMD scan steps via `split_at_checked(dim)` (`0` per-vector `slice_index_fail`).

See [BENCHMARK.md](BENCHMARK.md) for x86-64-v3 ASM audit and dual-VM KVM linear-scaling measurements.
