# velda-connection-pool

Generic, protocol-agnostic, per-core bitmap connection pooling provider for the Velda Edge Data Plane, backed directly by `velda_core::memory::MemoryArena`.

---

## Internal Topology

```text
               PoolManager::acquire(&ConnectionKey)
                                │
                                ▼
                   current_thread_lane() (Lane K)
                                │
           ┌────────────────────┴────────────────────┐
           ▼                                         ▼
  Sequential / Exclusive (lane.rs)         Multiplexed (multiplexed.rs)
  Per-Core Lane[K] (no hot-path lock)      Per-Core MuxShard[K]
  ┌───────────────────────────────┐        ┌───────────────────────────────────┐
  │ SubPoolPage (1 × 4 KiB page)  │        │ MuxGroup (ArenaRegion)            │
  │  • occupancy: u64 (64 slots)  │        │  • active_conns: u64 (64 conns)   │
  │  • coarse_ms expiry timestamps│        │  • streams: [AtomicU64; 64]       │
  │  • contiguous R[64] slots     │        │    (64 streams/conn via TZCNT)    │
  └───────────────┬───────────────┘        │  • contiguous R[64] slots         │
                  │                        └─────────────────┬─────────────────┘
                  ▼ TZCNT O(1) [HIT]                         ▼ TZCNT + CAS [HIT]
   SequentialLease / ExclusiveLease                    StreamLease (RAII)
```

---

## Checkout & Release Flow

```text
                   Request Ingress (Worker Lane K)
                                 │
                                 ▼
                    PoolManager.acquire(&key)
                                 │
              ┌──────────────────┴──────────────────┐
           [HIT]                                 [MISS]
              │                                     │
              ▼                                     ▼
     TZCNT bit scan on                     Direct connect backend
     SubPoolPage / MuxGroup                (frontline fallback)
              │                                     │
              └──────────────────┬──────────────────┘
                                 ▼
                     RAII Lease (0 allocs)
                                 │
                            Execute I/O
                                 │
                           Lease Dropped
                                 │
                    is_healthy && !draining?
                     ├── YES ──► set occupancy bit / release stream bit
                     └── NO  ──► close immediately (prevent FD leak)
```

---

## Component Roles

| Component | Responsibility | Invariant |
| :--- | :--- | :--- |
| [`ConnectionKey`](src/key.rs) | Compact lookup identity (`target_addr`, `protocol`, `sni`, `alpn`) | Zero heap allocs on hot path via TLS interning |
| [`PoolManager`](src/pool.rs) | Top-level orchestrator & metrics facade | Per-core lane routing; shares dynamic `OwnerId` in `MemoryArena` |
| [`ConnectionProfile`](src/profile.rs) | Protocol-driven checkout policy | `Sequential` (HTTP/1.1), `Exclusive` (L4 TCP), `Multiplexed` (HTTP/2/3/gRPC, up to 64 streams/conn) |
| [`SubPoolPage` / `CoreLanePool`](src/lane.rs) | Per-core 64-slot bitmap sub-pool backed by 4 KiB `ArenaRegion` | Single `u64` occupancy bitmap (`TZCNT` O(1)); coarse-ms idle expiry (`velda_core::clock::coarse_millis()`) |
| [`MuxGroup` / `MultiplexedPool`](src/multiplexed.rs) | Contiguous 64-conn × 64-stream bitmap multiplexer on `ArenaRegion` | Lock-free stream acquire/release over `[AtomicU64; 64]` bitmaps; zero hot-path `Instant::now()` |
| [`PageAlignedSlab`](src/slab.rs) | Page-aligned contiguous typed storage on `ArenaRegion` | Backed directly by `acquire_or_dedicated(..., FLAG_LOCAL)` |
| [`SequentialLease` / `ExclusiveLease`](src/lease.rs) | Transactional & exclusive RAII loan handles | Auto-returns healthy sockets on drop; closes dirty sockets (0 B alloc) |
| [`PooledResource`](src/resource.rs) | Resource health & lifecycle contract | Coarse millisecond timestamps (`u64`), zero `Instant::now()` syscalls |
| [`PoolConfig`](src/config.rs) | Hardware-calibrated pool limits & idle timeouts | Continuous sizing from `HardwareTopology` |

---

## Multi-Lane Striping & Shadow Logistics

To uphold the **Frontline Traffic Worker vs Shadow Logistics** invariant:

```text
 Worker Thread (Lane K)                 Shadow Worker (Lane K, SCHED_IDLE)
          │                                        │
          ▼                                        ▼
  acquire_lease() (Hot Path)               prewarm_lane(K) & reclaim_lane(K)
          │                                        │
          ├─► 1. Probe Lane[K] (O(1) TZCNT)        ├─► Reclaim expired slots (coarse_millis)
          │                                        │
          └─► 2. Direct connect fallback           └─► release_to_lane(K, conn) /
                 (never spawns warmup)                 register_warmed_to_lane(K, conn)
```

- **Thread-Local Lane Binding**: `set_current_thread_lane(worker_id)` pairs each Traffic Worker and its companion Shadow Worker to the same lane index `K`.
- **Shadow-Owned Reclamation**: `reclaim_lane(worker_id)` sweeps expired idle connections per core in the background without hot-path `Instant::now()` overhead.
- **Zero Coordination Flags**: Each lane has a single Shadow companion executing sequentially, eliminating lock flags such as `is_warming`.

---

## Verification

```bash
cargo clippy -p velda-connection-pool --all-targets --all-features -- -D warnings
cargo test -p velda-connection-pool
```
