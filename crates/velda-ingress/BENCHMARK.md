# velda-ingress Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-ingress --bench hotpath
  ```

## velda-ingress Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| next_connection_id() atomic monotonic | 0.70 ns | 0.71 ns | 0.72 ns | 1427.35 M/s | 0.00 | 0 B |
| IngressBinding::from_transport (TCP TLS) | 25.28 ns | 26.83 ns | 26.90 ns | 39.55 M/s | 1.00 | 6 B |
| IngressBinding::from_transport (UDP QUIC) | 18.11 ns | 22.73 ns | 23.24 ns | 55.21 M/s | 1.00 | 5 B |
