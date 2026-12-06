use std::sync::Arc;
use std::time::Duration;

use velda_core::Endpoint;
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::clock::init_clock;
use velda_discovery::Discovery;
use velda_lb::{Maglev, RoundRobin, SelectionContext};
use velda_upstream::{HealthConfig, Upstream, UpstreamTimeouts};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn make_endpoints(n: usize) -> Vec<Endpoint> {
    (0..n)
        .map(|i| Endpoint::from_v4([10, 0, 1, (i + 1) as u8], 8080, 100))
        .collect()
}

fn main() {
    pin_to_core(0);
    init_clock();

    let eps = make_endpoints(16);
    let discovery = Discovery::new_explicit(eps.clone());

    let up_rr = Upstream::new(
        "users-rr",
        "http1",
        Arc::clone(&discovery),
        RoundRobin::new(),
        UpstreamTimeouts::http(
            Duration::from_millis(500),
            Duration::from_secs(30),
            Duration::from_secs(5),
        ),
    )
    .with_health_config(HealthConfig::default());

    let up_maglev = Upstream::new(
        "users-maglev",
        "http1",
        Arc::clone(&discovery),
        Maglev::new(65537),
        UpstreamTimeouts::http(
            Duration::from_millis(500),
            Duration::from_secs(30),
            Duration::from_secs(5),
        ),
    );

    let ctx_hash = SelectionContext::with_hash_bytes(b"tenant-42-session-99");
    let _ = up_rr.select_endpoint();
    let _ = up_maglev.select_endpoint_with_context(&ctx_hash);

    let target_ep = (eps[0].ip, eps[0].port_be);

    let results = vec![
        measure(
            "Upstream::select_endpoint (RoundRobin, 16 eps)",
            50,
            10_000,
            || up_rr.select_endpoint().unwrap(),
        ),
        measure(
            "Upstream::select_endpoint_with_context (Maglev, 16 eps)",
            50,
            10_000,
            || up_maglev.select_endpoint_with_context(&ctx_hash).unwrap(),
        ),
        measure("HealthTracker::is_healthy (healthy ep)", 50, 10_000, || {
            up_rr.health().is_healthy(&target_ep)
        }),
        measure("HealthTracker::record_success", 50, 10_000, || {
            up_rr.health().record_success(&target_ep)
        }),
    ];

    print_markdown_table("velda-upstream Hot-Path Microbenchmarks", &results);
}
