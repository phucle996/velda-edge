# velda-grpc Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-grpc --bench hotpath
  ```

## velda-grpc Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| encode_grpc_frame (64 B, reused buf) | 2.45 ns | 2.57 ns | 3.12 ns | 408.76 M/s | 0.00 | 0 B |
| encode_grpc_frame (1 KiB, reused buf) | 10.92 ns | 11.43 ns | 12.21 ns | 91.57 M/s | 0.00 | 0 B |
| encode_grpc_frame (64 KiB, reused buf) | 1.14 µs | 1.20 µs | 1.24 µs | 873.61 K/s | 0.00 | 0 B |
| decode_grpc_frame (64 B) | 30.51 ns | 32.09 ns | 33.07 ns | 32.78 M/s | 1.00 | 40 B |
| decode_grpc_frame (1 KiB) | 41.91 ns | 44.53 ns | 46.09 ns | 23.86 M/s | 1.00 | 40 B |
| decode_grpc_frame (64 KiB) | 70.71 ns | 82.44 ns | 89.83 ns | 14.14 M/s | 1.00 | 40 B |
