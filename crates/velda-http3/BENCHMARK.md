# velda-http3 Benchmarks

## Environment & Methodology
- **CPU**: 11th Gen Intel(R) Core(TM) i5-11400H @ 2.70GHz (6 cores / 12 threads, pinned to core 0 via `sched_setaffinity`)
- **Kernel**: Linux `7.0.0-44-generic`
- **Compiler**: `rustc 1.98.0` (`--release` / `bench` profile)
- **Harness**: `velda_core::bench_harness` (`CLOCK_MONOTONIC_RAW`, warmup rounds, p50/p95/p99 over batched samples, isolated Pass-2 allocation audit via `BenchAllocator` disabled during timing)
- **Reproduce**:
  ```bash
  cargo bench -p velda-http3 --bench hotpath
  ```

## velda-http3 Hot-Path Microbenchmarks

| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| varint::decode_varint_slice (4-byte) | 2.20 ns | 2.21 ns | 2.52 ns | 454.05 M/s | 0.00 | 0 B |
| huffman::encode_huffman (57 B, reused buf) | 39.38 ns | 43.63 ns | 43.74 ns | 25.39 M/s | 0.00 | 0 B |
| huffman::decode_huffman (57 B) | 151.58 ns | 157.67 ns | 162.43 ns | 6.60 M/s | 1.00 | 63 B |
| qpack::encode_qpack_request (reused buf) | 160.12 ns | 169.51 ns | 178.56 ns | 6.25 M/s | 0.00 | 0 B |
| qpack::decode_qpack (request) | 523.19 ns | 599.15 ns | 608.49 ns | 1.91 M/s | 13.00 | 267 B |
| qpack::decode_qpack (response) | 164.48 ns | 176.77 ns | 221.61 ns | 6.08 M/s | 4.00 | 62 B |
| frame::encode_frame (DATA 1 KiB, reused buf) | 14.75 ns | 16.13 ns | 19.86 ns | 67.79 M/s | 0.00 | 0 B |
| frame::decode_frame (DATA 1 KiB) | 27.65 ns | 29.88 ns | 32.96 ns | 36.17 M/s | 1.00 | 40 B |
