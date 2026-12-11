# velda-tls Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-tls --bench hotpath
  ```

## velda-tls Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| SniConfigResolver::lookup exact (N=100) | 16.27 ns | 17.13 ns | 22.64 ns | 61.46 M/s | 0.00 | 0 B |
| SniConfigResolver::lookup wildcard (N=100) | 34.73 ns | 35.84 ns | 36.09 ns | 28.79 M/s | 0.00 | 0 B |
| SniConfigResolver::lookup miss (N=100) | 28.46 ns | 29.61 ns | 29.80 ns | 35.14 M/s | 0.00 | 0 B |
| SniConfigResolver::lookup exact (N=1000) | 14.92 ns | 15.51 ns | 15.65 ns | 67.03 M/s | 0.00 | 0 B |
| SniConfigResolver::lookup wildcard (N=1000) | 33.45 ns | 34.38 ns | 35.43 ns | 29.89 M/s | 0.00 | 0 B |
| SniConfigResolver::lookup miss (N=1000) | 27.96 ns | 28.53 ns | 28.72 ns | 35.77 M/s | 0.00 | 0 B |
