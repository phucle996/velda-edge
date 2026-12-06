# velda-observability Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-observability --bench hotpath
  ```

## velda-observability Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| MetricsStore::record_stream_completion (H1->H1) | 27.84 ns | 30.40 ns | 30.82 ns | 35.92 M/s | 0.00 | 0 B |
| MetricsStore::record_stream_completion (H2->H1) | 25.87 ns | 26.75 ns | 26.87 ns | 38.65 M/s | 0.00 | 0 B |
| MetricsStore::pool_hit | 8.02 ns | 8.71 ns | 8.80 ns | 124.67 M/s | 0.00 | 0 B |
| MetricsStore::pool_eviction | 8.02 ns | 8.65 ns | 8.73 ns | 124.67 M/s | 0.00 | 0 B |
| MetricsStore::snapshot (6 cores) | 2.07 µs | 2.14 µs | 2.16 µs | 482.33 K/s | 1.00 | 29.5 KiB |
| MetricsSnapshot::delta_since | 3.34 µs | 3.37 µs | 3.38 µs | 299.05 K/s | 2.00 | 59.0 KiB |
