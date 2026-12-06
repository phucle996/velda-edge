# velda-router Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-router --bench hotpath
  ```

## velda-router Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| HTTP Exact+Host hit (N=100) | 36.83 ns | 67.81 ns | 71.15 ns | 27.15 M/s | 0.00 | 0 B |
| HTTP Prefix+WildcardHost hit (N=100) | 26.23 ns | 26.97 ns | 27.08 ns | 38.13 M/s | 0.00 | 0 B |
| HTTP Miss (N=100) | 9.19 ns | 10.78 ns | 14.35 ns | 108.87 M/s | 0.00 | 0 B |
| L4 TCP lookup (N=1,000) | 0.86 ns | 0.86 ns | 1.25 ns | 1166.18 M/s | 0.00 | 0 B |
| L4 UDP lookup (N=1,000) | 0.80 ns | 1.01 ns | 1.14 ns | 1250.78 M/s | 0.00 | 0 B |
| HTTP Exact+Host hit (N=1000) | 37.16 ns | 39.41 ns | 44.47 ns | 26.91 M/s | 0.00 | 0 B |
| HTTP Prefix+WildcardHost hit (N=1000) | 33.25 ns | 39.50 ns | 51.36 ns | 30.07 M/s | 0.00 | 0 B |
| HTTP Miss (N=1000) | 9.62 ns | 10.01 ns | 10.83 ns | 103.93 M/s | 0.00 | 0 B |
| gRPC Service+Method+Auth hit (N=100) | 83.05 ns | 97.61 ns | 110.73 ns | 12.04 M/s | 0.00 | 0 B |
| HTTP Exact+Host hit (N=5000) | 42.55 ns | 46.57 ns | 53.67 ns | 23.50 M/s | 0.00 | 0 B |
| HTTP Prefix+WildcardHost hit (N=5000) | 31.37 ns | 32.45 ns | 34.38 ns | 31.88 M/s | 0.00 | 0 B |
| HTTP Miss (N=5000) | 9.85 ns | 10.17 ns | 10.66 ns | 101.50 M/s | 0.00 | 0 B |
