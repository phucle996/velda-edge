use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use velda_lb::{
    Endpoint, EndpointMetrics, LoadBalancer, Maglev, RingHash, RoundRobin, SelectionContext,
    WeightedRoundRobin,
};

struct TrackingAllocator {
    alloc_count: AtomicU64,
    dealloc_count: AtomicU64,
    live_bytes: AtomicI64,
}

impl TrackingAllocator {
    const fn new() -> Self {
        Self {
            alloc_count: AtomicU64::new(0),
            dealloc_count: AtomicU64::new(0),
            live_bytes: AtomicI64::new(0),
        }
    }

    fn live_bytes(&self) -> i64 {
        self.live_bytes.load(Ordering::SeqCst)
    }

    fn alloc_count(&self) -> u64 {
        self.alloc_count.load(Ordering::SeqCst)
    }
}

// SAFETY: Delegates directly to `System` while tracking allocation counts with atomics.
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.alloc_count.fetch_add(1, Ordering::Relaxed);
        self.live_bytes
            .fetch_add(layout.size() as i64, Ordering::Relaxed);
        // SAFETY: Caller upholds `GlobalAlloc::alloc` layout preconditions.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.dealloc_count.fetch_add(1, Ordering::Relaxed);
        self.live_bytes
            .fetch_sub(layout.size() as i64, Ordering::Relaxed);
        // SAFETY: Caller passes pointer/layout previously allocated by `System.alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static TRACKER: TrackingAllocator = TrackingAllocator::new();

fn make_test_endpoints(count: usize) -> Vec<Endpoint> {
    (0..count)
        .map(|i| Endpoint::from_v4([10, 0, 0, (i + 1) as u8], 8080, ((i % 5) + 1) as u32))
        .collect()
}

#[test]
fn memory_leak_and_zero_alloc() {
    verify_round_robin_zero_alloc();
    verify_swrr_no_leak();
    verify_maglev_and_ring_hash_no_leak();
    verify_worker_threads_zero_alloc();
    verify_metrics_no_leak();
}

fn verify_round_robin_zero_alloc() {
    let endpoints = make_test_endpoints(5);
    let balancer = RoundRobin::new();
    let ctx = SelectionContext::NONE;

    let _ = balancer.select(&endpoints, &ctx);
    let allocs_before = TRACKER.alloc_count();
    for _ in 0..100_000 {
        let _ = std::hint::black_box(balancer.select(&endpoints, &ctx));
    }
    assert_eq!(allocs_before, TRACKER.alloc_count());
}

fn verify_swrr_no_leak() {
    let endpoints = make_test_endpoints(5);
    let baseline_bytes = TRACKER.live_bytes();

    {
        let balancer = Arc::new(WeightedRoundRobin::new());
        let mut handles = Vec::new();
        for _ in 0..16 {
            let b_clone = Arc::clone(&balancer);
            let eps_clone = endpoints.clone();
            handles.push(std::thread::spawn(move || {
                let ctx = SelectionContext::NONE;
                for _ in 0..10_000 {
                    let _ = std::hint::black_box(b_clone.select(&eps_clone, &ctx));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    assert_eq!(TRACKER.live_bytes(), baseline_bytes);
}

fn verify_maglev_and_ring_hash_no_leak() {
    let endpoints_v1 = make_test_endpoints(5);
    let endpoints_v2 = make_test_endpoints(10);

    {
        let maglev = Arc::new(Maglev::new(257));
        let ring = Arc::new(RingHash::new());
        let _ = maglev.select(&endpoints_v1, &SelectionContext::with_hash(1));
        let _ = ring.select(&endpoints_v1, &SelectionContext::with_hash(1));
    }

    let run_churn_cycle = || {
        let maglev = Arc::new(Maglev::new(257));
        let ring = Arc::new(RingHash::new());
        let mut handles = Vec::new();
        for w in 0..8 {
            let m_clone = Arc::clone(&maglev);
            let r_clone = Arc::clone(&ring);
            let eps1 = endpoints_v1.clone();
            let eps2 = endpoints_v2.clone();
            handles.push(std::thread::spawn(move || {
                let ctx = SelectionContext::with_hash(w as u64);
                for i in 0..2_000 {
                    let eps = if i % 2 == 0 { &eps1 } else { &eps2 };
                    let _ = m_clone.select(eps, &ctx);
                    let _ = r_clone.select(eps, &ctx);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    };

    run_churn_cycle();
    run_churn_cycle();
    let baseline_bytes = TRACKER.live_bytes();

    run_churn_cycle();
    let cycle2_bytes = TRACKER.live_bytes();

    run_churn_cycle();
    let cycle3_bytes = TRACKER.live_bytes();

    assert!((cycle2_bytes - baseline_bytes).abs() <= 256);
    assert!((cycle3_bytes - cycle2_bytes).abs() <= 256);
}

fn verify_worker_threads_zero_alloc() {
    let endpoints = make_test_endpoints(5);
    let balancer = Arc::new(RoundRobin::new());
    let swrr = Arc::new(WeightedRoundRobin::new());

    for _ in 0..32 {
        let _ = balancer.select(&endpoints, &SelectionContext::NONE);
        let _ = swrr.select(&endpoints, &SelectionContext::NONE);
    }

    let workers = 8;
    let barrier = Arc::new(std::sync::Barrier::new(workers + 1));
    let mut handles = Vec::new();
    for _ in 0..workers {
        let b1 = Arc::clone(&balancer);
        let b2 = Arc::clone(&swrr);
        let eps = endpoints.clone();
        let b = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let ctx = SelectionContext::NONE;
            let _ = b1.select(&eps, &ctx);
            let _ = b2.select(&eps, &ctx);
            b.wait();
            for _ in 0..100_000 {
                let _ = std::hint::black_box((b1.select(&eps, &ctx), b2.select(&eps, &ctx)));
            }
            b.wait();
        }));
    }

    barrier.wait();
    let allocs_start = TRACKER.alloc_count();
    barrier.wait();
    let allocs_end = TRACKER.alloc_count();

    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(allocs_start, allocs_end);
}

fn verify_metrics_no_leak() {
    let baseline_bytes = TRACKER.live_bytes();

    {
        let metrics = Arc::new(EndpointMetrics::new());
        let mut handles = Vec::new();
        for _ in 0..16 {
            let m = Arc::clone(&metrics);
            handles.push(std::thread::spawn(move || {
                for i in 0..10_000 {
                    m.inc_inflight();
                    m.inc_active();
                    if i % 10 == 0 {
                        m.record_latency_nanos(1_000_000);
                    }
                    m.dec_active();
                    m.dec_inflight();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(metrics.active_connections(), 0);
        assert_eq!(metrics.inflight_requests(), 0);
    }

    assert_eq!(TRACKER.live_bytes(), baseline_bytes);
}
