# velda-http2 Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-http2 --bench hotpath
  ```

## velda-http2 Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| sanitize_workspace_headers (5 hdrs) | 97.47 ns | 99.84 ns | 105.52 ns | 10.26 M/s | 0.00 | 0 B |
| HpackEncoder::encode_request (reused buf) | 258.02 ns | 261.31 ns | 263.81 ns | 3.88 M/s | 0.00 | 0 B |
| HpackEncoder::encode_response (reused buf) | 165.58 ns | 171.25 ns | 174.81 ns | 6.04 M/s | 0.00 | 0 B |
| HpackDecoder::decode (request block) | 978.22 ns | 998.45 ns | 1.03 µs | 1.02 M/s | 0.02 | 148 B |
| HpackDecoder::decode (response block) | 269.38 ns | 295.30 ns | 300.01 ns | 3.71 M/s | 0.00 | 0 B |
