use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_lb::{
    Endpoint, EndpointMetrics, LeastConnections, LoadBalancer, Maglev, PeakEwma, PowerOfTwoChoices,
    Random, RingHash, RoundRobin, SelectionContext, WeightedRandom, WeightedRoundRobin,
};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn make_endpoints(count: usize) -> Vec<Endpoint> {
    (0..count)
        .map(|i| {
            Endpoint::from_v4(
                [10, 0, (i / 256) as u8, (i % 256) as u8],
                8080 + (i as u16),
                ((i % 10) + 1) as u32,
            )
        })
        .collect()
}

fn main() {
    pin_to_core(0);

    let endpoints = make_endpoints(16);
    let metrics_slice: Vec<EndpointMetrics> = (0..endpoints.len())
        .map(|i| {
            let m = EndpointMetrics::new();
            m.set_active_connections((i as u32) + 1);
            m.set_inflight_requests((i as u32) + 2);
            m.set_latency_ewma_nanos(100_000 * ((i as u64) + 1));
            m
        })
        .collect();

    let ctx_none = SelectionContext::NONE;
    let ctx_metrics = SelectionContext::NONE.with_metrics_slice(&metrics_slice);
    let ctx_hash = SelectionContext::with_hash_bytes(b"user-session-0192837465");

    let rr = RoundRobin::new();
    let rnd = Random::new();
    let wrnd = WeightedRandom::new();
    let swrr = WeightedRoundRobin::new();
    let lc = LeastConnections::new();
    let p2c = PowerOfTwoChoices::new();
    let ewma = PeakEwma::new();
    let maglev = Maglev::new(65537);
    let ring = RingHash::new();

    let _ = maglev.select(&endpoints, &ctx_hash);
    let _ = ring.select(&endpoints, &ctx_hash);

    let results = vec![
        measure("RoundRobin (16 eps)", 50, 10_000, || {
            rr.select(&endpoints, &ctx_none)
        }),
        measure("Random (16 eps)", 50, 10_000, || {
            rnd.select(&endpoints, &ctx_none)
        }),
        measure("WeightedRandom (16 eps)", 50, 10_000, || {
            wrnd.select(&endpoints, &ctx_none)
        }),
        measure("WeightedRoundRobin SWRR (16 eps)", 50, 10_000, || {
            swrr.select(&endpoints, &ctx_none)
        }),
        measure("LeastConnections slice (16 eps)", 50, 10_000, || {
            lc.select(&endpoints, &ctx_metrics)
        }),
        measure("PowerOfTwoChoices slice (16 eps)", 50, 10_000, || {
            p2c.select(&endpoints, &ctx_metrics)
        }),
        measure("PeakEwma slice (16 eps)", 50, 10_000, || {
            ewma.select(&endpoints, &ctx_metrics)
        }),
        measure("Maglev consistent hash (16 eps)", 50, 10_000, || {
            maglev.select(&endpoints, &ctx_hash)
        }),
        measure("RingHash consistent hash (16 eps)", 50, 10_000, || {
            ring.select(&endpoints, &ctx_hash)
        }),
    ];

    print_markdown_table("velda-lb Hot-Path Microbenchmarks", &results);
}
