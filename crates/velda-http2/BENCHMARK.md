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
| sanitize_workspace_headers (5 hdrs) | 96.84 ns | 100.93 ns | 105.19 ns | 10.33 M/s | 0.00 | 0 B |
| HpackEncoder::encode_request (reused buf) | 317.81 ns | 325.61 ns | 334.90 ns | 3.15 M/s | 0.00 | 0 B |
| HpackEncoder::encode_response (reused buf) | 205.05 ns | 213.96 ns | 220.31 ns | 4.88 M/s | 0.00 | 0 B |
| HpackDecoder::decode (request block) | 1.05 µs | 1.08 µs | 1.09 µs | 950.63 K/s | 22.00 | 530 B |
| HpackDecoder::decode (response block) | 228.49 ns | 231.78 ns | 256.94 ns | 4.38 M/s | 2.00 | 53 B |
