use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use velda_connection_pool::{
    CompactPoolKey, MultiplexedPool, PoolManager, PoolableResource, current_thread_lane,
    set_current_thread_lane,
};

#[derive(Debug)]
struct MockConnection {
    _peer: (u128, u16),
    created_at: Instant,
    last_used: Instant,
    healthy: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

impl MockConnection {
    fn new(peer: (u128, u16)) -> Self {
        Self {
            _peer: peer,
            created_at: Instant::now(),
            last_used: Instant::now(),
            healthy: Arc::new(AtomicBool::new(true)),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl PoolableResource for MockConnection {
    fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire)
    }

    fn created_at(&self) -> Instant {
        self.created_at
    }

    fn last_used_at(&self) -> Instant {
        self.last_used
    }

    fn touch(&mut self) {
        self.last_used = Instant::now();
    }

    fn touch_at(&mut self, now: Instant) {
        self.last_used = now;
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
    let max_streams = 100;

    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 0);
    assert!(!pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    pool.register_warmed_to_lane(addr, worker_lane, MockConnection::new(addr), max_streams);
    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 1);
    assert!(pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    set_current_thread_lane(worker_lane);
    let mut leases = Vec::new();
    for _ in 0..75 {
        let lease = pool.acquire_stream(&addr, Duration::from_secs(30)).unwrap();
        leases.push(lease);
    }

    assert!(!pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    pool.register_warmed_to_lane(addr, worker_lane, MockConnection::new(addr), max_streams);
    assert_eq!(pool.connection_count_for_lane(&addr, worker_lane), 2);
    assert!(pool.has_headroom_for_lane(&addr, worker_lane, max_streams));

    drop(leases);
}
