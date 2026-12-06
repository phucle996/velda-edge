use std::time::Duration;

use velda_connection_pool::{
    CompactPoolKey, PoolConfig, PoolManager, PoolableResource, set_current_thread_lane,
};
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::clock::{coarse_millis, init_clock};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

#[derive(Debug)]
struct MockConn {
    healthy: bool,
    created_ms: u64,
    last_used_ms: u64,
}

impl MockConn {
    fn new() -> Self {
        let now = coarse_millis();
        Self {
            healthy: true,
            created_ms: now,
            last_used_ms: now,
        }
    }
}

impl PoolableResource for MockConn {
    #[inline]
    fn is_healthy(&self) -> bool {
        self.healthy
    }
    #[inline]
    fn close(&mut self) {
        self.healthy = false;
    }
    #[inline]
    fn created_at_ms(&self) -> u64 {
        self.created_ms
    }
    #[inline]
    fn last_used_at_ms(&self) -> u64 {
        self.last_used_ms
    }
    #[inline]
    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_ms = now_ms;
    }
}

fn main() {
    pin_to_core(0);
    init_clock();
    set_current_thread_lane(0);

    let cfg = PoolConfig {
        max_idle_per_key: 64,
        idle_timeout: Duration::from_secs(60),
        max_lifetime: Some(Duration::from_secs(3600)),
        ..Default::default()
    };
    let pool = PoolManager::<CompactPoolKey, MockConn>::with_config(cfg);

    let key_hit = CompactPoolKey::tcp(
        velda_core::lut::ip::v4_to_u128(0x0a00_0001),
        8080u16.to_be(),
    );
    let key_miss = CompactPoolKey::tcp(
        velda_core::lut::ip::v4_to_u128(0x0a00_0099),
        9999u16.to_be(),
    );
    pool.release(&key_hit, MockConn::new(), true, false);

    let ttl = Duration::from_secs(60);

    let results = vec![
        measure(
            "PoolManager::acquire+release (local lane hit)",
            50,
            5_000,
            || {
                let conn = pool.acquire(&key_hit, ttl).unwrap();
                pool.release(&key_hit, conn, true, false);
            },
        ),
        measure(
            "PoolManager::acquire_with_safe_idle_ms+release",
            50,
            5_000,
            || {
                let conn = pool
                    .acquire_with_safe_idle_ms(&key_hit, 60_000, None)
                    .unwrap();
                pool.release(&key_hit, conn, true, false);
            },
        ),
        measure("PoolManager::acquire (local lane miss)", 50, 5_000, || {
            pool.acquire(&key_miss, ttl).is_some()
        }),
    ];

    print_markdown_table("velda-connection-pool Hot-Path Microbenchmarks", &results);
}
