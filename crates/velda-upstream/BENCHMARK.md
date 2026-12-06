# velda-upstream Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-upstream --bench hotpath
  ```

## velda-upstream Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| Upstream::select_endpoint (RoundRobin, 16 eps) | 13.15 ns | 13.64 ns | 13.68 ns | 76.03 M/s | 0.00 | 0 B |
| Upstream::select_endpoint_with_context (Maglev, 16 eps) | 19.82 ns | 20.79 ns | 20.85 ns | 50.46 M/s | 0.00 | 0 B |
| HealthTracker::is_healthy (healthy ep) | 12.99 ns | 13.91 ns | 14.07 ns | 77.00 M/s | 0.00 | 0 B |
| HealthTracker::record_success | 10.03 ns | 11.06 ns | 11.22 ns | 99.74 M/s | 0.00 | 0 B |
