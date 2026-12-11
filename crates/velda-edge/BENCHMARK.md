# velda-edge Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-edge --bench hotpath
  ```

## velda-edge Runtime Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| SharedRuntime::load (ArcSwap lock-free) | 10.50 ns | 11.91 ns | 12.90 ns | 95.23 M/s | 0.00 | 0 B |
| PipelineTable::tcp_pipeline (HTTP hit, N=128) | 1.07 ns | 1.23 ns | 1.39 ns | 935.98 M/s | 0.00 | 0 B |
| PipelineTable::tcp_pipeline (gRPC hit, N=128) | 1.03 ns | 1.04 ns | 1.57 ns | 972.38 M/s | 0.00 | 0 B |
| PipelineTable::udp_pipeline (HTTP/3 hit, N=128) | 1.17 ns | 1.18 ns | 1.34 ns | 851.50 M/s | 0.00 | 0 B |
| PipelineTable::tcp_pipeline (miss, N=128) | 0.80 ns | 0.95 ns | 1.10 ns | 1250.78 M/s | 0.00 | 0 B |
