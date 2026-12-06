# velda-connection-pool Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-connection-pool --bench hotpath
  ```

## velda-connection-pool Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| PoolManager::acquire+release (local lane hit) | 35.80 ns | 37.34 ns | 38.47 ns | 27.93 M/s | 0.00 | 0 B |
| PoolManager::acquire_with_safe_idle_ms+release | 35.80 ns | 38.22 ns | 39.12 ns | 27.93 M/s | 0.00 | 0 B |
| PoolManager::acquire (local lane miss) | 12.12 ns | 13.00 ns | 13.28 ns | 82.48 M/s | 0.00 | 0 B |
