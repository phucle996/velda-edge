# velda-plugin Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-plugin --bench hotpath
  ```

## velda-plugin Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| pre_route::ip_filter (CIDR allow hit) | 71.93 ns | 79.00 ns | 85.05 ns | 13.90 M/s | 0.00 | 0 B |
| pre_route::resource_limit | 18.19 ns | 18.95 ns | 19.52 ns | 54.98 M/s | 0.00 | 0 B |
| pre_route::waf_lite (clean URI+hdrs) | 53.74 ns | 56.86 ns | 64.74 ns | 18.61 M/s | 0.00 | 0 B |
| pre_upstream::rate_limit (token bucket) | 250.49 ns | 259.92 ns | 261.95 ns | 3.99 M/s | 2.00 | 33 B |
| pre_upstream::header_mutation (set+rm) | 56.00 ns | 59.76 ns | 70.07 ns | 17.86 M/s | 0.00 | 0 B |
| post_response::security_headers | 313.12 ns | 335.67 ns | 345.92 ns | 3.19 M/s | 7.00 | 50 B |
| post_response::cors (origin hit) | 77.26 ns | 78.75 ns | 89.05 ns | 12.94 M/s | 0.00 | 0 B |
