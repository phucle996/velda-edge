# velda-etp

External Third-Party (`velda-etp`) Data Source Connection & Page-Aligned Arena Engine for the Velda Edge Data Plane.

`velda-etp` manages persistent, application-scoped connection pools to independently deployed third-party infrastructure clusters (`redis`, `clickhouse`, `s3`, `loki`, `elasticsearch`, `otlp`, `kafka`, `statsd`). Connections live across the application lifecycle (`etp.bin`) rather than individual plugin lifecycles (`plugins.bin`), allowing multiple plugins to share a bounded connection arena and surviving plugin reloads with zero reconnection storms.

---

## End-to-End Operational Flow

```text
  velda-sync (etp.json -> etp.bin [magic: "VETP"])
        │
        ▼
  registry::reconcile(&current_registry, &new_configs)
        │
        ├─► cfg.fingerprint() == existing.fingerprint  [64-bit u64-block FNV-1a]
        │     └──► Arc::clone(existing)  (0 reconnect, active EtpPageArena preserved)
        │
        └─► New or modified ETP entry
              ├──► registry::build_instance(cfg)
              │      ├──► Allocates isolated L3-aligned EtpPageArena (64×64B = 1 page/lane)
              │      └──► Compiles ColdConnectBlueprint (ip_u128, TLS 1.2/1.3, [u64; 4] pin)
              └──► Shadow lane leader runs etp_table.prewarm_lane(l3_lane).await on reload/tick
                     │
                     ▼
  Plugin (on Frontline/Shadow Worker core i) calls etp.acquire().await
        │
        ├─► Fast Path (Warm Hit in per-core LaneArena[i], L1D bitmask):
        │     1. Read ready_bitmap: AtomicU64 (1-Bit Ref Count, 64 slots/core)
        │     2. idx = ready_bitmap.trailing_zeros()                [1-cycle hardware TZCNT]
        │     3. Claim bit via LOCK BTR (ready[idx]=0, busy[idx]=1)
        │     4. AGU computes slot_ptr = region + (idx << 6)        [0 ALU add, 0 multiply]
        │     5. prefetcht1(slot_ptr) keeps Slot[idx] in L2 (never pollutes L1D)
        │     6. Return 16-byte <Kind>Lease(lane, idx) (DerefMut -> &mut EtpStream in-place)
        │
        ├─► Slow Path (On-demand connect into free bit 0..64):
        │     1. Claim empty bit via ClaimedSlotGuard (100% async-cancel-safe)
        │     2. Connect via ColdConnectBlueprint (integer SocketAddr + Session Ticket PSK)
        │     3. Commit in-place at Slot[idx] (prefetcht1 L2) -> return <Kind>Lease
        │
        ├─► On I/O Error During Plugin Flush:
        │     ├─► lease.reconnect().await        ──► Reconnects & overwrites Slot[idx] in-place
        │     └─► lease.recreate_in_background() ──► Discards broken slot on Drop (0 hot-path spawn)
        │
        └─► On Lease Drop:
              └─► Healthy ──► Updates last_used_sec (AtomicU64 coarse_sec()),
                              prefetcht2 (parks Slot[idx] in L3),
                              sets ready_bitmap[idx] = 1 (LOCK OR)
              (Shadow worker velda-shadow-{i} runs reclaim_lane(i) + prewarm_lane(i) every 2s)
```

---

## Memory Layout (`EtpPageArena<C>` -> `Box<[LaneArena<C>]>`)

Each ETP instance (`id`) allocates $K = \sum_{d=0}^{L-1} \lceil C_d / 8 \rceil$ isolated `LaneArena<C>` instances aligned strictly within physical L3 cache domains (`velda_core::hardware::plan_etp_l3_lanes`), with a fixed 64-slot `u64` bitmask per lane and one designated Shadow Worker leader (`rank & 7 == 0`) per lane:

```text
  Per-Core LaneArena<C> (1 per worker_id, 64B cache-line isolated):
  ┌───────────────────────────────────────────────────────────────────────────────────┐
  │ ArenaControlLine (64 Bytes, align=64, L1D-Pinned via _MM_HINT_T0 / pldl1keep)     │
  │   • ready_bitmap: AtomicU64  (64 bits: 1 = warm & idle)                           │
  │   • busy_bitmap:  AtomicU64  (64 bits: 1 = leased or connecting)                  │
  │   • init_bitmap:  AtomicU64  (64 bits: 1 = initialized connection C)              │
  │   • _pad:         [u8; 40]                                                        │
  ├───────────────────────────────────────────────────────────────────────────────────┤
  │ ArenaRegion (4096 Bytes = EXACT 1 OS page for 64B slots, align=4096, L2/L3)       │
  │   • Slot[0]  (64B, align=64): [ conn: EtpStream | last_used_sec: AtomicU64 ]      │
  │   • Slot[1]  (64B, align=64): [ conn: EtpStream | last_used_sec: AtomicU64 ]      │
  │   • ...                                                                           │
  │   • Slot[63] (64B, align=64): [ conn: EtpStream | last_used_sec: AtomicU64 ]      │
  └───────────────────────────────────────────────────────────────────────────────────┘
```

---

## Crate Structure & Ownership Boundaries

| Module | Responsibility | Key Invariants |
| :--- | :--- | :--- |
| [`arena.rs`](src/arena.rs) | Per-core 64-slot `u64` bitmap arena (`EtpPageArena<C>` / `LaneArena<C>`) & cancel-safe [`ClaimedSlotGuard`](src/arena.rs) | Compile-time asserted `64B` control line, `64B` slot size (`4096B` = 1 page/core), `16B` lease; L1D bitmaps + L2/L3 slot prefetch |
| [`connect.rs`](src/connect.rs) | Cold-path connection blueprint (`ColdConnectBlueprint`), integer IP target (`ColdTargetAddr`), TLS 1.2/1.3 compiler, and `[u64; 4]` SHA-256 cert pinning | `velda_core::lut::ip` integer `SocketAddr`; 128-bit `SeqLock` LKG DNS freeze; zero-alloc stack-only `sha256_u64x4`; `Resumption::in_memory_sessions(64)` |
| [`config.rs`](src/config.rs) | Declarative ETP schema (`EtpEntryConfig`, `EtpKind`, `EtpPoolSettings`) & 64-bit block FNV-1a fingerprinting | 8-byte `u64::from_le_bytes` chunk hashing; canonical JSON settings normalization |
| [`registry.rs`](src/registry.rs) | Flat `EtpRegistry`, `EtpInstance`, `EtpBackend` enum, and Make-Before-Break `reconcile()` | Zero OOP getter wrappers; `O(1)` fingerprint comparison preserves unchanged pools across reloads |
| [`error.rs`](src/error.rs) | Typed [`EtpError`](src/error.rs) hierarchy | Explicit `Config`, `Io`, `Tls`, `PoolExhausted`, `Timeout`, `NotFound`, `KindMismatch` variants |
| [`redis/`](src/redis/mod.rs) | `RedisEtp` & 24-byte `RedisLease` | Pre-bakes pipelined RESP2 `[AUTH + SELECT db]` handshake executed in a single RTT on connect |
| [`clickhouse/`](src/clickhouse/mod.rs) | `ClickHouseEtp` & 24-byte `ClickHouseLease` | In-place HTTP/HTTPS `EtpStream` pool; plugins read `etp.config` to pre-bake their own query prefixes |
| [`s3/`](src/s3/mod.rs) | `S3Etp` & 24-byte `S3Lease` | Persistent S3 / MinIO transport pool with region, bucket, and credential metadata |
| [`loki/`](src/loki/mod.rs) | `LokiEtp` & 24-byte `LokiLease` | Persistent Grafana Loki transport pool with optional `tenant_id` and auth metadata |
| [`elasticsearch/`](src/elasticsearch/mod.rs) | `ElasticsearchEtp` & 24-byte `ElasticsearchLease` | Persistent Elasticsearch / OpenSearch transport pool |
| [`otlp/`](src/otlp/mod.rs) | `OtlpEtp` & 24-byte `OtlpLease` | Multi-instance OTLP Collector pool (`http_protobuf`, `http_json`, `grpc`) shared across logs, metrics, and traces |
| [`kafka/`](src/kafka/mod.rs) | `KafkaEtp` & 24-byte `KafkaLease` | Round-robin multi-broker persistent TCP/TLS pool |
| [`statsd/`](src/statsd/mod.rs) | `StatsdEtp` & 24-byte `StatsdLease` | Pre-connected `tokio::net::UdpSocket` arena (`64B` slot per socket) for `Standard` and `DogStatsd` emission |

---

## Division of Responsibilities: `velda-etp` vs `velda-plugin`

- **`velda-etp` owns Connection Mechanics & Pool Lifecycle**:
  - Allocates the `k * 4096B` arena, resolves/freezes integer IPs, performs TCP + TLS 1.2/1.3 / mTLS / SHA-256 cert-pin handshakes, executes session-level authentication (such as Redis `AUTH` + `SELECT`), and lends out 24-byte in-place `<Kind>Lease` guards (`DerefMut` to `EtpStream` or `UdpSocket`).
- **`velda-plugin` owns Domain Logic & Wire Frame Baking**:
  - Reads static endpoint/credential metadata from `etp.config` once at startup to bake its own complete request frame prefix (e.g., ClickHouse `INSERT INTO ... FORMAT RowBinary`, Loki `/loki/api/v1/push`, S3 `SigV4` headers, or OTLP `/v1/logs` vs `/v1/metrics` vs `/v1/traces`).
  - Borrows a `<Kind>Lease` during background flush cycles on Shadow Workers, writes its pre-baked buffer directly onto the leased stream, and invokes `lease.reconnect().await` in-place if an idle socket was closed by the remote server.

---

## Verification

```bash
cargo test -p velda-etp
cargo clippy -p velda-etp --all-targets -- -D warnings
```
