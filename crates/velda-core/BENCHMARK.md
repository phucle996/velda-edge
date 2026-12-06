# velda-core Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-core --bench hotpath --features bench-harness
  ```

## velda-core Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| clock::coarse_millis() | 0.25 ns | 0.25 ns | 0.25 ns | 4046.94 M/s | 0.00 | 0 B |
| fnv1a_hash_32(24B) | 8.05 ns | 12.08 ns | 18.10 ns | 124.26 M/s | 0.00 | 0 B |
| request_id::format_hex32_bytes (SIMD) | 1.70 ns | 2.19 ns | 2.68 ns | 587.58 M/s | 0.00 | 0 B |
| request_id::next_request_id | 28.56 ns | 37.76 ns | 38.33 ns | 35.02 M/s | 1.00 | 32 B |
| HeaderWorkspace::get_prehashed (8 hdrs, hit) | 1.67 ns | 1.68 ns | 1.84 ns | 598.30 M/s | 0.00 | 0 B |
| HeaderWorkspace::get (8 hdrs, str hit) | 12.54 ns | 13.50 ns | 13.78 ns | 79.76 M/s | 0.00 | 0 B |
| HeaderWorkspace::get_prehashed (miss) | 2.67 ns | 2.91 ns | 2.98 ns | 373.93 M/s | 0.00 | 0 B |
| HeaderWorkspace::clear + 4 inserts (reused) | 49.83 ns | 54.95 ns | 70.94 ns | 20.07 M/s | 0.00 | 0 B |
| MemoryArena::acquire+drop (1 page = 4 KiB) | 34.49 ns | 35.68 ns | 36.82 ns | 29.00 M/s | 0.00 | 0 B |
| MemoryArena::acquire+drop (16 pages = 64 KiB) | 45.25 ns | 47.85 ns | 48.50 ns | 22.10 M/s | 0.00 | 0 B |
| MemoryArena::enter_read_epoch+drop | 0.67 ns | 0.81 ns | 0.90 ns | 1491.65 M/s | 0.00 | 0 B |
