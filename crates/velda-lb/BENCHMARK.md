# velda-lb Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-lb --bench hotpath
  ```

## velda-lb Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| RoundRobin (16 eps) | 6.59 ns | 7.70 ns | 8.03 ns | 151.70 M/s | 0.00 | 0 B |
| Random (16 eps) | 2.03 ns | 2.19 ns | 2.28 ns | 491.64 M/s | 0.00 | 0 B |
| WeightedRandom (16 eps) | 12.29 ns | 13.29 ns | 14.64 ns | 81.36 M/s | 0.00 | 0 B |
| WeightedRoundRobin SWRR (16 eps) | 21.34 ns | 23.39 ns | 23.65 ns | 46.86 M/s | 0.00 | 0 B |
| LeastConnections slice (16 eps) | 33.19 ns | 34.27 ns | 39.27 ns | 30.13 M/s | 0.00 | 0 B |
| PowerOfTwoChoices slice (16 eps) | 6.99 ns | 7.17 ns | 8.08 ns | 142.97 M/s | 0.00 | 0 B |
| PeakEwma slice (16 eps) | 7.47 ns | 8.00 ns | 8.84 ns | 133.94 M/s | 0.00 | 0 B |
| Maglev consistent hash (16 eps) | 13.29 ns | 13.74 ns | 19.77 ns | 75.25 M/s | 0.00 | 0 B |
| RingHash consistent hash (16 eps) | 18.57 ns | 19.39 ns | 19.61 ns | 53.86 M/s | 0.00 | 0 B |
