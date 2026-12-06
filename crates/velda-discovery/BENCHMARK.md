# velda-discovery Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-discovery --bench hotpath
  ```

## velda-discovery Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| DnsCache::get (positive hit) | 50.40 ns | 58.75 ns | 418.64 ns | 19.84 M/s | 0.00 | 0 B |
| DnsCache::get (negative NXDOMAIN hit) | 61.17 ns | 65.17 ns | 77.46 ns | 16.35 M/s | 0.00 | 0 B |
| DnsCache::get (miss) | 46.35 ns | 50.23 ns | 52.03 ns | 21.58 M/s | 0.00 | 0 B |
| Discovery::current_endpoints (ArcSwap load) | 18.23 ns | 19.06 ns | 19.24 ns | 54.87 M/s | 0.00 | 0 B |
