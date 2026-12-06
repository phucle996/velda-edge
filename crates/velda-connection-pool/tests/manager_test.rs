use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_connection_pool::probed_max_idle_per_key;
use velda_connection_pool::{
    CompactPoolKey, ConnectionProfile, PROTO_HTTP2, PoolConfig, PoolManager, PoolStats,
    PoolableResource,
};
use velda_core::clock::coarse_millis;

#[derive(Debug)]
struct MockConn(usize, u64, AtomicBool);

impl PoolableResource for MockConn {
    fn is_healthy(&self) -> bool {
        self.2.load(Ordering::Acquire)
    }
    fn created_at_ms(&self) -> u64 {
        self.1
    }
    fn last_used_at_ms(&self) -> u64 {
        self.1
    }
    fn touch(&mut self) {
        self.1 = coarse_millis();
    }
    fn touch_at_ms(&mut self, now_ms: u64) {
        self.1 = now_ms;
    }
    fn close(&mut self) {
        self.2.store(false, Ordering::Release);
    }
}

#[test]
fn pool_config_defaults() {
    let cfg = PoolConfig::default();
    assert_eq!(cfg.max_idle_per_key, probed_max_idle_per_key());
    assert!((16..=4096).contains(&cfg.max_idle_per_key));
    assert_eq!(cfg.idle_timeout, Duration::from_secs(30));
    assert_eq!(cfg.max_lifetime, Some(Duration::from_secs(3600)));

    let p2 = PoolManager::<String, MockConn>::with_workers(2);
    assert_eq!(p2.config().max_idle_per_key, 64);
    let p64 = PoolManager::<String, MockConn>::with_workers(64);
    assert_eq!(p64.config().max_idle_per_key, 64);
}

#[test]
fn pool_stats_hit_ratio() {
    let mut stats = PoolStats::default();
    assert_eq!(stats.hit_ratio(), 0.0);

    stats.hits = 75;
    stats.misses = 25;
    assert!((stats.hit_ratio() - 0.75).abs() < f64::EPSILON);
}

#[test]
fn acquire_miss_then_hit() {
    let pool = PoolManager::<String, MockConn>::new();
    let key = "backend_1".to_string();

    let miss = pool.acquire(&key, Duration::from_secs(30));
    assert!(miss.is_none());
    assert!(!pool.has_pool(&key));
    assert_eq!(pool.stats().misses, 1);
    assert_eq!(pool.stats().hits, 0);

    let conn = MockConn(1, coarse_millis(), AtomicBool::new(true));
    pool.release(&key, conn, true, false);
    assert!(pool.has_pool(&key));
    assert_eq!(pool.total_idle_conns(), 1);
    assert_eq!(pool.stats().releases, 1);

    let hit = pool.acquire(&key, Duration::from_secs(30));
    assert!(hit.is_some());
    assert_eq!(hit.unwrap().0, 1);
    assert_eq!(pool.stats().hits, 1);
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn drain_key_and_matching() {
    let pool = PoolManager::<String, MockConn>::new();
    let k1 = "svc_auth".to_string();
    let k2 = "svc_pay".to_string();

    pool.release(
        &k1,
        MockConn(1, coarse_millis(), AtomicBool::new(true)),
        true,
        false,
    );
    pool.release(
        &k2,
        MockConn(2, coarse_millis(), AtomicBool::new(true)),
        true,
        false,
    );
    assert_eq!(pool.total_idle_conns(), 2);
    assert_eq!(pool.total_pool_containers(), 2);

    let drained = pool.drain_key(&k1);
    assert_eq!(drained, 1);
    assert_eq!(pool.total_idle_conns(), 1);
    assert_eq!(pool.total_pool_containers(), 1);

    let drained2 = pool.drain_matching(|k| k.starts_with("svc_"));
    assert_eq!(drained2, 1);
    assert_eq!(pool.total_idle_conns(), 0);
    assert_eq!(pool.total_pool_containers(), 0);
}

#[test]
fn ensure_and_has_pool() {
    let pool = PoolManager::<String, MockConn>::new();
    let key = "service_x".to_string();

    assert!(!pool.has_pool(&key));
    assert!(pool.ensure_pool(&key));
    assert!(pool.has_pool(&key));
    assert_eq!(pool.total_pool_containers(), 1);
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn acquire_lease_auto_return() {
    let pool = Arc::new(PoolManager::<String, MockConn>::new());
    let key = "service_lease".to_string();

    pool.release(
        &key,
        MockConn(42, coarse_millis(), AtomicBool::new(true)),
        true,
        false,
    );
    assert_eq!(pool.total_idle_conns(), 1);

    {
        let lease = pool.acquire_lease(&key, Duration::from_secs(30));
        assert!(lease.is_some());
        let lease = lease.unwrap();
        assert_eq!(lease.0, 42);
        assert_eq!(pool.total_idle_conns(), 0);
    }

    assert_eq!(pool.total_idle_conns(), 1);
}

#[test]
fn prune_and_clear() {
    let pool = PoolManager::<String, MockConn>::new();
    let k1 = "k1".to_string();
    let k2 = "k2".to_string();

    assert!(pool.ensure_pool(&k1));
    assert!(pool.ensure_pool(&k2));
    assert_eq!(pool.total_pool_containers(), 2);

    let pruned = pool.prune_empty_pools(Duration::ZERO);
    assert_eq!(pruned, 2);
    assert_eq!(pool.total_pool_containers(), 0);

    pool.release(
        &k1,
        MockConn(1, coarse_millis(), AtomicBool::new(true)),
        true,
        false,
    );
    pool.release(
        &k2,
        MockConn(2, coarse_millis(), AtomicBool::new(true)),
        true,
        false,
    );
    assert_eq!(pool.total_idle_conns(), 2);

    pool.clear();
    assert_eq!(pool.total_idle_conns(), 0);
    assert_eq!(pool.total_pool_containers(), 0);
}

#[test]
fn reject_unhealthy_or_draining() {
    let pool = PoolManager::<String, MockConn>::new();
    let key = "target".to_string();

    let unhealthy = MockConn(1, coarse_millis(), AtomicBool::new(false));
    pool.release(&key, unhealthy, true, false);
    assert_eq!(pool.total_idle_conns(), 0);

    let non_reusable = MockConn(2, coarse_millis(), AtomicBool::new(true));
    pool.release(&key, non_reusable, false, false);
    assert_eq!(pool.total_idle_conns(), 0);

    let draining = MockConn(3, coarse_millis(), AtomicBool::new(true));
    pool.release(&key, draining, true, true);
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn profile_sequential() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConn>::new());
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);
    let profile = ConnectionProfile::sequential(key, Duration::from_secs(30));

    assert!(pool.acquire_profile(&profile).is_none());
    assert_eq!(pool.stats().misses, 1);

    let conn = MockConn(100, coarse_millis(), AtomicBool::new(true));
    let lease = pool.register_profile(&profile, conn);
    assert_eq!(lease.0, 100);

    drop(lease);
    assert_eq!(pool.total_idle_conns(), 1);

    let hit_lease = pool.acquire_profile(&profile);
    assert!(hit_lease.is_some());
    let hit_lease = hit_lease.unwrap();
    assert_eq!(hit_lease.0, 100);
    assert_eq!(pool.stats().hits, 1);
    assert_eq!(pool.total_idle_conns(), 0);

    hit_lease.release(false);
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn profile_exclusive() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConn>::new());
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 9090u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);
    let profile = ConnectionProfile::exclusive(key, Duration::from_secs(30));

    assert!(pool.acquire_profile(&profile).is_none());

    let conn = MockConn(200, coarse_millis(), AtomicBool::new(true));
    let lease = pool.register_profile(&profile, conn);
    assert_eq!(lease.0, 200);

    lease.release(true);
    assert_eq!(pool.total_idle_conns(), 1);

    let hit = pool.acquire_profile(&profile).unwrap();
    assert_eq!(hit.0, 200);
    assert_eq!(pool.total_idle_conns(), 0);

    drop(hit);
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn profile_multiplexed() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConn>::new());
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 443u16.to_be());
    let key = CompactPoolKey::new(addr.0, addr.1, PROTO_HTTP2, 1, 1);
    let profile = ConnectionProfile::multiplexed(key, Duration::from_secs(30), 2);

    assert!(pool.acquire_profile(&profile).is_none());
    assert_eq!(pool.stats().misses, 1);

    let conn = MockConn(300, coarse_millis(), AtomicBool::new(true));
    let stream1 = pool.register_profile(&profile, conn);
    assert_eq!(stream1.0, 300);

    let stream2 = pool.acquire_profile(&profile);
    assert!(stream2.is_some());
    let stream2 = stream2.unwrap();
    assert_eq!(stream2.0, 300);
    assert_eq!(pool.stats().hits, 1);

    let stream3 = pool.acquire_profile(&profile);
    assert!(stream3.is_none());
    assert_eq!(pool.stats().misses, 2);

    drop(stream2);
    let stream3_retry = pool.acquire_profile(&profile);
    assert!(stream3_retry.is_some());
    assert_eq!(stream3_retry.unwrap().0, 300);
    assert_eq!(pool.stats().hits, 2);

    stream1.release(false);
    let after_goaway = pool.acquire_profile(&profile);
    assert!(after_goaway.is_none());
}

#[test]
fn drain_multiplexed() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConn>::new());
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 8443u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);
    let profile = ConnectionProfile::multiplexed(key, Duration::from_millis(10), 10);

    let conn = MockConn(400, coarse_millis(), AtomicBool::new(true));
    let stream = pool.register_profile(&profile, conn);
    assert_eq!(pool.multiplexed().total_connections(), 1);

    drop(stream);
    let drained = pool.drain_key(&key);
    assert_eq!(drained, 1);
    assert_eq!(pool.multiplexed().total_connections(), 0);
}
