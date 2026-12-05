mod common;

use std::collections::HashMap;
use std::time::Instant;

use common::{CountingAllocator, format_duration};
use velda_lb::{
    Endpoint, EndpointMetrics, LeastConnections, LoadBalancer, Maglev, PeakEwma, PowerOfTwoChoices,
    Random, RingHash, RoundRobin, SelectionContext, WeightedRandom, WeightedRoundRobin,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

fn make_endpoints(count: usize) -> Vec<Endpoint> {
    (0..count)
        .map(|i| {
            let port = 8080 + (i as u16);
            let weight = ((i % 10) + 1) as u32;
            Endpoint::from_v4([10, 0, (i / 256) as u8, (i % 256) as u8], port, weight)
        })
        .collect()
}

fn bench_single<LB: LoadBalancer>(
    name: &str,
    lb: &LB,
    endpoints: &[Endpoint],
    ctx: &SelectionContext<'_>,
    iters: usize,
) {
    let _ = lb.select(endpoints, ctx);
    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(lb.select(endpoints, ctx));
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    let ns_op = elapsed.as_nanos() as f64 / iters as f64;
    let ops_sec = (iters as f64 / elapsed.as_secs_f64()) as u64;
    println!(
        "| **{name}** | {iters} | {} | **{ns_op:.2} ns** | **{:.2}** | {ops_sec} ops/s |",
        format_duration(elapsed),
        allocs as f64 / iters as f64,
    );
}

fn bench_algorithm_latencies() {
    println!("### 1. Algorithm Selection Latency & Zero-Allocation Verification\n");
    println!("| Algorithm | Iterations | Total Time | Latency / op | Allocs / op | Throughput |");
    println!("| :--- | :--- | :--- | :--- | :--- | :--- |");

    let endpoints = make_endpoints(10);
    let iters = 1_000_000;
    let ctx = SelectionContext::NONE;

    bench_single("RoundRobin", &RoundRobin::new(), &endpoints, &ctx, iters);
    bench_single("Random", &Random::new(), &endpoints, &ctx, iters);
    bench_single(
        "WeightedRandom",
        &WeightedRandom::new(),
        &endpoints,
        &ctx,
        iters,
    );
    bench_single(
        "WeightedRoundRobin (SWRR)",
        &WeightedRoundRobin::new(),
        &endpoints,
        &ctx,
        iters,
    );

    let mut metrics_map = HashMap::new();
    let mut metrics_slice = Vec::new();
    for (i, ep) in endpoints.iter().enumerate() {
        let m = EndpointMetrics::new();
        m.set_active_connections((i as u32) + 1);
        m.set_inflight_requests((i as u32) + 2);
        m.set_latency_ewma_nanos(100_000 * ((i as u64) + 1));
        metrics_map.insert((ep.ip, ep.port_be), m);

        let ms = EndpointMetrics::new();
        ms.set_active_connections((i as u32) + 1);
        ms.set_inflight_requests((i as u32) + 2);
        ms.set_latency_ewma_nanos(100_000 * ((i as u64) + 1));
        metrics_slice.push(ms);
    }
    let ctx_metrics = SelectionContext::NONE
        .with_metrics(&metrics_map)
        .with_metrics_slice(&metrics_slice);

    bench_single(
        "PowerOfTwoChoices (P2C)",
        &PowerOfTwoChoices::new(),
        &endpoints,
        &ctx_metrics,
        iters,
    );
    bench_single(
        "LeastConnections",
        &LeastConnections::new(),
        &endpoints,
        &ctx_metrics,
        iters,
    );
    bench_single(
        "PeakEwma",
        &PeakEwma::new(),
        &endpoints,
        &ctx_metrics,
        iters,
    );

    let ctx_hash = SelectionContext::with_hash(0xdeadbeef12345678);
    bench_single(
        "Maglev (65,537 slots)",
        &Maglev::new(65537),
        &endpoints,
        &ctx_hash,
        iters,
    );
    bench_single("RingHash", &RingHash::new(), &endpoints, &ctx_hash, iters);
    println!();
}

fn bench_maglev_scaling() {
    println!("### 2. Maglev Constant-Time O(1) Lookup Verification across N Backends\n");
    println!("| Backends (N) | Total Time | Latency / op | Allocs / op | Complexity |");
    println!("| :--- | :--- | :--- | :--- | :--- |");

    let iters = 500_000;
    let counts = [5, 10, 25, 50, 100];
    let ctx = SelectionContext::with_hash(0x123456789abcdef0);

    for &n in &counts {
        let endpoints = make_endpoints(n);
        let maglev = Maglev::new(65537);
        let _ = maglev.select(&endpoints, &ctx);

        ALLOCATOR.reset();
        let start = Instant::now();
        for _ in 0..iters {
            let _ = std::hint::black_box(maglev.select(&endpoints, &ctx));
        }
        let elapsed = start.elapsed();
        let (allocs, _) = ALLOCATOR.snapshot();
        let ns_op = elapsed.as_nanos() as f64 / iters as f64;

        println!(
            "| N = {n} | {} | {ns_op:.2} ns | {:.2} | **O(1)** |",
            format_duration(elapsed),
            allocs as f64 / iters as f64
        );
    }
    println!();
}

fn main() {
    bench_algorithm_latencies();
    bench_maglev_scaling();
}
