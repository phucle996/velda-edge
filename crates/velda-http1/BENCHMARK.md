# velda-http1 Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-http1 --bench hotpath
  ```

## velda-http1 Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| decode_request (GET / 2 hdrs) | 181.07 ns | 280.54 ns | 280.68 ns | 5.52 M/s | 1.94 | 2.1 KiB |
| decode_request (REST GET 6 hdrs) | 537.78 ns | 557.20 ns | 577.05 ns | 1.86 M/s | 7.94 | 2.3 KiB |
| decode_request (POST 1 KiB body) | 565.83 ns | 583.53 ns | 591.91 ns | 1.77 M/s | 5.94 | 2.2 KiB |
| encode_request_head (reused buf) | 31.94 ns | 33.76 ns | 33.90 ns | 31.31 M/s | 0.00 | 0 B |
| encode_response (200 OK + 1 KiB body, reused buf) | 33.90 ns | 34.86 ns | 44.14 ns | 29.50 M/s | 0.00 | 0 B |
| decode_response (200 OK + 1 KiB body) | 457.39 ns | 485.56 ns | 521.61 ns | 2.19 M/s | 4.94 | 2.2 KiB |
