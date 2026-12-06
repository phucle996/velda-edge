# velda-observability

High-performance observability, metrics collection, and distributed tracing instrumentation for the Velda Edge Data Plane.

> [!IMPORTANT]
> **Subsystem Invariant**: `Observability Must Not Degrade Hot-Path Latency`.
> Telemetry collection must utilize atomic counters, thread-local aggregators, and zero-allocation log formatters to avoid stalling request execution.

---

## 1. Responsibilities

- **Metrics**: Lock-free counters, gauges, and latency histograms stored in `MemoryArena` (`ArenaRegion<CoreSlotRow>`) for active connections, request rates, error codes, and byte throughput (always 100%, never sampled).
- **Unified Telemetry (`telemetry`)**: Non-blocking 256B `TelemetryRecord` streaming into a per-core `2 MiB` `SpscTelemetryRing` (`ArenaRegion` from `velda_core::memory::MemoryArena`), rotated through per-core `64`-slot `SubPool`s (`ArenaRegion`-backed record buffers + `AlignedBitmap(AtomicU64)` + `64`-byte `TelemetryBatchSlot` headers with `leases` refcounting) inside `TelemetryStore`, waking subscribers on `flush_interval_ms` or `>= 32` queued batches. Trace fields sit in Cache Line 0 (`0..64` B) and derive zero-trust W3C IDs locally so both log shippers and OTLP trace exporters consume the same pooled `TelemetryBatch` without duplicate emits or ring buffers.
- **Sampling (`sampling`)**: Thread-local Weyl-sequence threshold gates (`HttpSampling` by status class + `shed`, `GrpcSampling` by canonical status code + `shed`) keeping Log + Trace emission atomic at <1 ns without hashing. Note: true request counts remain exact via Metrics (`emitted_total` reflects sampled volume).
