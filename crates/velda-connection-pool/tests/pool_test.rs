use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_connection_pool::{
    ALPN_NONE, CompactPoolKey, ConnectionProfile, PROTO_HTTP1, PROTO_HTTP2, PoolConfig,
    PoolManager, PoolableResource,
};
use velda_core::clock::coarse_millis;

#[derive(Debug)]
struct MockConnection {
    peer: (u128, u16),
    created_at_ms: u64,
    last_used_ms: u64,
    healthy: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl MockConnection {
    fn new(peer: (u128, u16)) -> Self {
        let now = coarse_millis();
        Self {
            peer,
            created_at_ms: now,
            last_used_ms: now,
            healthy: Arc::new(AtomicBool::new(true)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn with_created_at_ms(peer: (u128, u16), created_at_ms: u64) -> Self {
        Self {
            peer,
            created_at_ms,
            last_used_ms: coarse_millis(),
            healthy: Arc::new(AtomicBool::new(true)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl PoolableResource for MockConnection {
    fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire)
    }

    fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    fn last_used_at_ms(&self) -> u64 {
        self.last_used_ms
    }

    fn touch(&mut self) {
        self.last_used_ms = coarse_millis();
    }

    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_ms = now_ms;
    }

    fn close(&mut self) {
        self.healthy.store(false, Ordering::Release);
        self.closed.store(true, Ordering::Release);
    }
}

#[test]
fn acquire_and_lease_lifecycle() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConnection>::new());
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a00000a), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);

    assert!(pool.acquire(&key, Duration::from_secs(30)).is_none());
    assert_eq!(pool.stats().misses, 1);
    assert_eq!(pool.total_pool_containers(), 0);
    assert_eq!(pool.total_idle_conns(), 0);

    pool.release(&key, MockConnection::new(addr), true, false);
    assert_eq!(pool.total_pool_containers(), 1);
    assert_eq!(pool.total_idle_conns(), 1);
    assert_eq!(pool.stats().releases, 1);

    {
        let lease = pool.acquire_lease(&key, Duration::from_secs(30));
        assert!(lease.is_some());
        let lease = lease.unwrap();
        assert_eq!(lease.peer, addr);
        assert_eq!(pool.stats().hits, 1);
        assert_eq!(pool.total_idle_conns(), 0);
    }

    assert_eq!(pool.total_idle_conns(), 1);

    {
        let lease = pool.acquire_lease(&key, Duration::from_secs(30)).unwrap();
        lease.release(false);
    }
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn protocol_and_sni_isolation() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a000001), 443u16.to_be());

    let key_h1 = CompactPoolKey::new(addr.0, addr.1, PROTO_HTTP1, 1, ALPN_NONE);
    let key_h2 = CompactPoolKey::new(addr.0, addr.1, PROTO_HTTP2, 1, ALPN_NONE);
    let key_other_sni = CompactPoolKey::new(addr.0, addr.1, PROTO_HTTP2, 2, ALPN_NONE);
    let key_tcp = CompactPoolKey::tcp(addr.0, addr.1);

    pool.release(&key_h1, MockConnection::new(addr), true, false);
    assert_eq!(pool.total_idle_conns(), 1);

    assert!(pool.acquire(&key_h2, Duration::from_secs(30)).is_none());
    assert!(
        pool.acquire(&key_other_sni, Duration::from_secs(30))
            .is_none()
    );
    assert!(pool.acquire(&key_tcp, Duration::from_secs(30)).is_none());

    let acquired = pool.acquire(&key_h1, Duration::from_secs(30));
    assert!(acquired.is_some());
}

#[test]
fn capacity_and_lane_eviction() {
    let config = PoolConfig {
        max_idle_per_key: 2,
        max_concurrent_streams: 100,
        idle_timeout: Duration::from_secs(30),
        max_lifetime: None,
    };
    let pool = PoolManager::<CompactPoolKey, MockConnection>::with_config(config);
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a000002), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);

    let conn1 = MockConnection::new(addr);
    let conn1_closed = Arc::clone(&conn1.closed);
    let conn2 = MockConnection::new(addr);
    let conn3 = MockConnection::new(addr);
    let conn3_closed = Arc::clone(&conn3.closed);

    pool.release(&key, conn1, true, false);
    pool.release(&key, conn2, true, false);
    assert_eq!(pool.total_idle_conns(), 2);

    pool.release(&key, conn3, true, false);
    assert_eq!(pool.total_idle_conns(), 2);
    assert!(conn1_closed.load(Ordering::Acquire));
    assert!(!conn3_closed.load(Ordering::Acquire));
    assert_eq!(pool.stats().evictions, 1);

    assert!(pool.acquire(&key, Duration::from_secs(30)).is_some());
    assert!(pool.acquire(&key, Duration::from_secs(30)).is_some());
    assert!(pool.acquire(&key, Duration::from_secs(30)).is_none());
    assert_eq!(pool.total_idle_conns(), 0);
}

#[test]
fn expiration_and_eviction() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a000003), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);

    let expired_lifetime =
        MockConnection::with_created_at_ms(addr, coarse_millis().saturating_sub(7_200_000));
    let lifetime_closed = Arc::clone(&expired_lifetime.closed);
    pool.release(&key, expired_lifetime, true, false);

    let res = pool.acquire_with_lifetime(
        &key,
        Duration::from_secs(300),
        Some(Duration::from_secs(3600)),
    );
    assert!(res.is_none());
    assert!(lifetime_closed.load(Ordering::Acquire));
    assert_eq!(pool.total_idle_conns(), 0);

    let mut idle_conn = MockConnection::new(addr);
    idle_conn.last_used_ms = coarse_millis().saturating_sub(60_000);
    pool.release(&key, idle_conn, true, false);
    assert_eq!(pool.total_idle_conns(), 1);

    let evicted = pool.evict_expired(Duration::from_secs(10));
    assert_eq!(evicted, 1);
    assert_eq!(pool.total_idle_conns(), 0);
    assert_eq!(pool.stats().evictions, 1);
}

#[test]
fn empty_duration_pruning() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a000004), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);

    assert!(pool.ensure_pool(&key));
    assert_eq!(pool.total_pool_containers(), 1);

    let pruned = pool.prune_empty_pools(Duration::ZERO);
    assert_eq!(pruned, 1);
    assert_eq!(pool.total_pool_containers(), 0);

    pool.release(&key, MockConnection::new(addr), true, false);
    assert_eq!(pool.total_idle_conns(), 1);
    let pruned2 = pool.prune_empty_pools(Duration::ZERO);
    assert_eq!(pruned2, 0);
    assert_eq!(pool.total_pool_containers(), 1);

    let conn = pool.acquire(&key, Duration::from_secs(30)).unwrap();
    assert_eq!(pool.total_idle_conns(), 0);
    let pruned3 = pool.prune_empty_pools(Duration::from_secs(10));
    assert_eq!(pruned3, 0);
    assert_eq!(pool.total_pool_containers(), 1);

    pool.release(&key, conn, true, false);
    assert_eq!(pool.total_idle_conns(), 1);
}

#[test]
fn drain_matching_service() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let svc_addr = (velda_core::lut::ip::v4_to_u128(0x0a000101), 8080u16.to_be());
    let other_addr = (velda_core::lut::ip::v4_to_u128(0x0a000201), 8080u16.to_be());

    let k1 = CompactPoolKey::tcp(svc_addr.0, svc_addr.1);
    let k2 = CompactPoolKey::http1(svc_addr.0, svc_addr.1);
    let k_other = CompactPoolKey::tcp(other_addr.0, other_addr.1);

    pool.release(&k1, MockConnection::new(svc_addr), true, false);
    pool.release(&k2, MockConnection::new(svc_addr), true, false);
    pool.release(&k_other, MockConnection::new(other_addr), true, false);
    assert_eq!(pool.total_idle_conns(), 3);
    assert_eq!(pool.total_pool_containers(), 3);

    let drained = pool.drain_matching(|k| (k.target_ip(), k.port_be) == svc_addr);
    assert_eq!(drained, 2);
    assert_eq!(pool.total_idle_conns(), 1);
    assert_eq!(pool.total_pool_containers(), 1);

    assert!(pool.acquire(&k_other, Duration::from_secs(30)).is_some());
}

#[tokio::test]
async fn sharding_concurrency() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConnection>::new());
    let mut handles = Vec::new();

    for worker_id in 0..16 {
        let pool_clone = Arc::clone(&pool);
        let handle = tokio::spawn(async move {
            for i in 0..100 {
                let port = 8000 + (worker_id * 4 + (i % 4)) as u16;
                let addr = (velda_core::lut::ip::v4_to_u128(0x7F00_0001), port.to_be());
                let key = CompactPoolKey::tcp(addr.0, addr.1);

                let _ = pool_clone.acquire(&key, Duration::from_secs(30));
                pool_clone.release(&key, MockConnection::new(addr), true, false);

                let hit = pool_clone.acquire(&key, Duration::from_secs(30));
                assert!(hit.is_some());
                pool_clone.release(&key, hit.unwrap(), true, false);
            }
        });
        handles.push(handle);
    }

    for handle in handles {
        handle.await.unwrap();
    }

    let stats = pool.stats();
    assert_eq!(stats.hits + stats.misses, 3200);
    assert_eq!(stats.releases, 3200);
    assert!(stats.hits > 0);
    assert!(stats.misses > 0);
    assert!(stats.hit_ratio() > 0.0);
}

#[test]
fn profiles_integration() {
    let pool = Arc::new(PoolManager::<CompactPoolKey, MockConnection>::new());

    let addr_h1 = (velda_core::lut::ip::v4_to_u128(0x0a0a0101), 80u16.to_be());
    let key_h1 = CompactPoolKey::http1(addr_h1.0, addr_h1.1);
    let prof_h1 = ConnectionProfile::sequential(key_h1, Duration::from_secs(30));

    assert!(pool.acquire_profile(&prof_h1).is_none());
    let lease_h1 = pool.register_profile(&prof_h1, MockConnection::new(addr_h1));
    assert_eq!(lease_h1.peer, addr_h1);
    drop(lease_h1);
    assert_eq!(pool.total_idle_conns(), 1);

    let reacquired_h1 = pool.acquire_profile(&prof_h1);
    assert!(reacquired_h1.is_some());
    assert_eq!(pool.total_idle_conns(), 0);
    drop(reacquired_h1);
    assert_eq!(pool.total_idle_conns(), 1);

    let addr_tcp = (velda_core::lut::ip::v4_to_u128(0x0a0a0201), 9000u16.to_be());
    let key_tcp = CompactPoolKey::tcp(addr_tcp.0, addr_tcp.1);
    let prof_tcp = ConnectionProfile::exclusive(key_tcp, Duration::from_secs(30));

    assert!(pool.acquire_profile(&prof_tcp).is_none());
    let lease_tcp = pool.register_profile(&prof_tcp, MockConnection::new(addr_tcp));
    lease_tcp.release(true);
    assert_eq!(pool.total_idle_conns(), 2);

    let reacquired_tcp = pool.acquire_profile(&prof_tcp).unwrap();
    drop(reacquired_tcp);
    assert_eq!(pool.total_idle_conns(), 1);

    let addr_h2 = (velda_core::lut::ip::v4_to_u128(0x0a0a0301), 443u16.to_be());
    let key_h2 = CompactPoolKey::new(addr_h2.0, addr_h2.1, PROTO_HTTP2, 3, 1);
    let prof_h2 = ConnectionProfile::multiplexed(key_h2, Duration::from_secs(30), 4);

    assert!(pool.acquire_profile(&prof_h2).is_none());
    let s1 = pool.register_profile(&prof_h2, MockConnection::new(addr_h2));
    assert_eq!(s1.peer, addr_h2);

    let s2 = pool.acquire_profile(&prof_h2).expect("stream 2");
    let s3 = pool.acquire_profile(&prof_h2).expect("stream 3");
    let s4 = pool.acquire_profile(&prof_h2).expect("stream 4");

    assert!(pool.acquire_profile(&prof_h2).is_none());

    drop(s3);
    drop(s4);

    let s5 = pool.acquire_profile(&prof_h2).expect("stream 5");
    drop(s1);
    drop(s2);
    drop(s5);
}

#[test]
fn safe_idle_75pct_cutoff() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let addr = (velda_core::lut::ip::v4_to_u128(0x0a000063), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);
    let idle_timeout = Duration::from_secs(100);

    let mut safe_conn = MockConnection::new(addr);
    safe_conn.last_used_ms = coarse_millis().saturating_sub(50_000);
    pool.release(&key, safe_conn, true, false);

    let acquired = pool.acquire(&key, idle_timeout);
    assert!(
        acquired.is_some(),
        "Connection idle for 50s should be safely acquired"
    );

    let mut at_risk_conn = MockConnection::new(addr);
    let at_risk_closed = Arc::clone(&at_risk_conn.closed);
    at_risk_conn.last_used_ms = coarse_millis().saturating_sub(80_000);
    pool.release(&key, at_risk_conn, true, false);

    let at_risk_acquired = pool.acquire(&key, idle_timeout);
    assert!(
        at_risk_acquired.is_none(),
        "Connection idle for 80s (> 75% cutoff) must not be acquired"
    );
    assert!(
        at_risk_closed.load(Ordering::Acquire),
        "At-risk connection must be closed upon acquire rejection"
    );
}
