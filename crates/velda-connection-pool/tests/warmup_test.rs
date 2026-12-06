use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use velda_connection_pool::{
    CompactPoolKey, MultiplexedPool, PoolManager, PoolableResource, current_thread_lane,
    set_current_thread_lane,
};
use velda_core::clock::coarse_millis;

#[derive(Debug)]
struct MockConnection {
    _peer: (u128, u16),
    created_at_ms: u64,
    last_used_ms: u64,
    healthy: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl MockConnection {
    fn new(peer: (u128, u16)) -> Self {
        let now = coarse_millis();
        Self {
            _peer: peer,
            created_at_ms: now,
            last_used_ms: now,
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
fn thread_lane_sync() {
    let lane_id = 7;
    set_current_thread_lane(lane_id);
    assert_eq!(current_thread_lane(), lane_id);

    let handle = std::thread::spawn(move || {
        set_current_thread_lane(lane_id);
        current_thread_lane()
    });
    let shadow_lane = handle.join().unwrap();
    assert_eq!(shadow_lane, lane_id);
}

#[test]
fn pool_manager_lane_warmup() {
    let pool = PoolManager::<CompactPoolKey, MockConnection>::new();
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 8080u16.to_be());
    let key = CompactPoolKey::tcp(addr.0, addr.1);
    let worker_lane = 3;

    assert_eq!(pool.idle_conns_for_lane(&key, worker_lane), 0);

    pool.release_to_lane(&key, worker_lane, MockConnection::new(addr));
    pool.release_to_lane(&key, worker_lane, MockConnection::new(addr));
    assert_eq!(pool.idle_conns_for_lane(&key, worker_lane), 2);

    set_current_thread_lane(worker_lane);
    let acquired = pool.acquire(&key, Duration::from_secs(30));
    assert!(acquired.is_some());
    assert_eq!(pool.idle_conns_for_lane(&key, worker_lane), 1);
}

#[test]
fn multiplexed_lane_warmup() {
    let pool =
        MultiplexedPool::<(u128, u16), MockConnection>::new().with_max_connections_per_key(2);
    let addr = (velda_core::lut::ip::v4_to_u128(0x7f000001), 9090u16.to_be());
    let worker_lane = 2;
    let max_streams = velda_connection_pool::MAX_STREAMS_PER_CONN;

    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 0);
    assert!(!pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    pool.register_warmed_to_lane(addr, worker_lane, MockConnection::new(addr), max_streams);
    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 1);
    assert!(pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    set_current_thread_lane(worker_lane);
    let mut leases = Vec::new();
    for _ in 0..48 {
        let lease = pool.acquire_stream(&addr, Duration::from_secs(30)).unwrap();
        leases.push(lease);
    }

    assert!(!pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    pool.register_warmed_to_lane(addr, worker_lane, MockConnection::new(addr), max_streams);
    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 2);
    assert!(pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    for _ in 0..16 {
        let lease = pool.acquire_stream(&addr, Duration::from_secs(30)).unwrap();
        leases.push(lease);
    }
    let overflow_lease = pool.acquire_stream(&addr, Duration::from_secs(30)).unwrap();
    assert_eq!(overflow_lease.conn_idx(), 1);
    leases.push(overflow_lease);

    drop(leases);
}
