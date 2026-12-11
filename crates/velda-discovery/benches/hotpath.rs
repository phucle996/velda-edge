use std::net::IpAddr;
use std::time::Duration;

use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::clock::init_clock;
use velda_discovery::{Discovery, DnsCache, Endpoint};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);
    init_clock();

    let cache = DnsCache::new();
    let ips: Vec<IpAddr> = vec!["10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap()];
    cache.insert_positive("api.internal", ips, Duration::from_secs(300));
    cache.insert_negative("nxdomain.internal", Duration::from_secs(60));

    let discovery = Discovery::new_explicit(vec![
        Endpoint::from_v4([10, 0, 0, 1], 8080, 100),
        Endpoint::from_v4([10, 0, 0, 2], 8080, 100),
    ]);

    let results = vec![
        measure("DnsCache::get (positive hit)", 50, 5_000, || {
            cache.get("api.internal")
        }),
        measure("DnsCache::get (negative NXDOMAIN hit)", 50, 5_000, || {
            cache.get("nxdomain.internal")
        }),
        measure("DnsCache::get (miss)", 50, 5_000, || {
            cache.get("missing.domain.internal")
        }),
        measure(
            "Discovery::current_endpoints (ArcSwap load)",
            50,
            10_000,
            || discovery.current_endpoints().len(),
        ),
    ];

    print_markdown_table("velda-discovery Hot-Path Microbenchmarks", &results);
}
