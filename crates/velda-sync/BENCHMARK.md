# velda-sync Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-sync --bench pipeline
  ```

## velda-sync Pipeline Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| pre_sync::decompress zstd (236 KiB raw) | 35.85 µs | 72.39 µs | 75.40 µs | 27.89 K/s | 6.00 | 754.8 KiB |
| pre_sync::decompress gzip (236 KiB raw) | 224.26 µs | 226.45 µs | 227.31 µs | 4.46 K/s | 5.00 | 504.0 KiB |
| SHA-256 integrity (236 KiB) | 125.78 µs | 126.94 µs | 127.55 µs | 7.95 K/s | 0.00 | 0 B |
| domain::route parse+validate (1,000 routes) | 659.53 µs | 690.47 µs | 708.28 µs | 1.52 K/s | 6010.00 | 611.8 KiB |
| domain::route compile VLDA .bin (1,000 routes) | 88.42 µs | 95.62 µs | 96.59 µs | 11.31 K/s | 2.00 | 125.2 KiB |
| domain::route unpack VLDA .bin (1,000 routes) | 260.46 µs | 273.44 µs | 275.53 µs | 3.84 K/s | 6001.00 | 308.6 KiB |
| domain::upstream parse+validate (200 upstreams) | 224.39 µs | 245.75 µs | 250.36 µs | 4.46 K/s | 1608.00 | 394.8 KiB |
| domain::upstream unpack VLDA .bin (200 upstreams) | 69.68 µs | 74.95 µs | 76.35 µs | 14.35 K/s | 1601.00 | 163.9 KiB |
