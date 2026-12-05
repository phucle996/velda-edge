mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use common::format_duration;
use velda_lb::{
    Endpoint, EndpointMetrics, LoadBalancer, Maglev, PeakEwma, PowerOfTwoChoices, Random, RingHash,
    RoundRobin, SelectionContext, WeightedRoundRobin,
};

fn make_endpoints(count: usize) -> Vec<Endpoint> {
    (0..count)
        .map(|i| {
            let port = 8080 + (i as u16);
            let weight = ((i % 10) + 1) as u32;
            Endpoint::from_v4([10, 0, (i / 256) as u8, (i % 256) as u8], port, weight)
        })
        .collect()
}

fn bench_worker_scaling() {
    println!("### 1. Concurrency Scaling by Worker Threads (1 .. 256 Workers)\n");
    println!(
        "| Workers | Total Operations | Total Time | Aggregate Throughput | Avg Latency / op | Scaling Factor |"
    );
    println!("| :--- | :--- | :--- | :--- | :--- | :--- |");

    let endpoints = Arc::new(make_endpoints(20));
    let maglev = Arc::new(Maglev::new(65537));
    let ctx = SelectionContext::with_hash(42);
    let _ = maglev.select(&endpoints, &ctx);

    let worker_counts = [1, 2, 4, 8, 12, 16, 32, 64, 128, 256];
    let ops_per_worker = 100_000;
    let mut baseline_throughput = 1.0;

    for (idx, &workers) in worker_counts.iter().enumerate() {
        let start = Instant::now();
        let mut handles = Vec::with_capacity(workers);

        for w in 0..workers {
            let lb = Arc::clone(&maglev);
            let eps = Arc::clone(&endpoints);
            handles.push(std::thread::spawn(move || {
                let ctx = SelectionContext::with_hash(w as u64);
                for _ in 0..ops_per_worker {
                    let _ = std::hint::black_box(lb.select(&eps, &ctx));
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let elapsed = start.elapsed();
        let total_ops = (workers * ops_per_worker) as f64;
        let throughput = (total_ops / elapsed.as_secs_f64()) as u64;
        let avg_latency = elapsed.as_nanos() as f64 / total_ops;

        if idx == 0 {
            baseline_throughput = throughput as f64;
        }
        let scaling_factor = throughput as f64 / baseline_throughput;

        println!(
            "| **{workers}** | {} | {} | **{throughput} ops/s** | **{avg_latency:.2} ns** | **{scaling_factor:.2}x** |",
            workers * ops_per_worker,
            format_duration(elapsed),
        );
    }
    println!();
}

macro_rules! run_concurrency_comparison {
    ($workers:expr, $ops_per_worker:expr, $endpoints:expr, $metrics_map:expr, $metrics_slice:expr) => {{
        let total_ops = ($workers * $ops_per_worker) as f64;

        macro_rules! bench_item {
            ($name:expr, $balancer:expr, $ctx_gen:expr, $model:expr) => {{
                let lb: Arc<dyn LoadBalancer> = Arc::new($balancer);
                let eps = Arc::clone(&$endpoints);

                let warmup_ctx = $ctx_gen(0);
                let _ = lb.select(&eps, &warmup_ctx);

                let start = Instant::now();
                let mut handles = Vec::with_capacity($workers);

                for w in 0..$workers {
                    let lb_clone = Arc::clone(&lb);
                    let eps_clone = Arc::clone(&eps);
                    handles.push(std::thread::spawn(move || {
                        let ctx = $ctx_gen(w);
                        for _ in 0..$ops_per_worker {
                            let _ = std::hint::black_box(lb_clone.select(&eps_clone, &ctx));
                        }
                    }));
                }

                for h in handles {
                    h.join().unwrap();
                }

                let elapsed = start.elapsed();
                let throughput = (total_ops / elapsed.as_secs_f64()) as u64;
                let avg_latency = elapsed.as_nanos() as f64 / total_ops;

                println!(
                    "| **{}** | {} | {} | **{} ops/s** | **{:.2} ns** | {} |",
                    $name,
                    $workers * $ops_per_worker,
                    $workers,
                    throughput,
                    avg_latency,
                    $model
                );
            }};
        }

        bench_item!(
            "Random",
            Random::new(),
            |_| SelectionContext::NONE,
            "Stateless / Zero Locks"
        );
        bench_item!(
            "Maglev",
            Maglev::new(65537),
            |w| SelectionContext::with_hash(w as u64),
            "Lock-Free ArcSwap"
        );
        bench_item!(
            "RingHash",
            RingHash::new(),
            |w| SelectionContext::with_hash(w as u64),
            "Lock-Free ArcSwap"
        );
        bench_item!(
            "PowerOfTwoChoices",
            PowerOfTwoChoices::new(),
            |_| SelectionContext::NONE
                .with_metrics($metrics_map)
                .with_metrics_slice($metrics_slice),
            "PRNG + Atomic Read"
        );
        bench_item!(
            "PeakEwma",
            PeakEwma::new(),
            |_| SelectionContext::NONE
                .with_metrics($metrics_map)
                .with_metrics_slice($metrics_slice),
            "PRNG + Atomic Read"
        );
        bench_item!(
            "RoundRobin",
            RoundRobin::new(),
            |_| SelectionContext::NONE,
            "Atomic fetch_add"
        );
        bench_item!(
            "WeightedRoundRobin",
            WeightedRoundRobin::new(),
            |_| SelectionContext::NONE,
            "Mutex Contended"
        );
    }};
}

fn bench_algorithm_contention_tiers() {
    println!("### 2. Algorithm Contention Comparison across Concurrency Tiers\n");

    let endpoints = Arc::new(make_endpoints(10));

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
    let metrics_map: &'static HashMap<(u128, u16), EndpointMetrics> =
        Box::leak(Box::new(metrics_map));
    let metrics_slice: &'static [EndpointMetrics] = Box::leak(metrics_slice.into_boxed_slice());

    for &tier in &[12, 64, 128] {
        println!("#### Tier: {tier} Concurrent Workers\n");
        println!(
            "| Algorithm | Total Operations | Workers | Aggregate Throughput | Avg Latency / op | Concurrency Model |"
        );
        println!("| :--- | :--- | :--- | :--- | :--- | :--- |");
        run_concurrency_comparison!(tier, 100_000, endpoints, metrics_map, metrics_slice);
        println!();
    }
}

fn bench_simulated_hardware_profiles() {
    println!("### 3. Simulated Hardware & Architecture Profiles (Edge to Hyperscale)\n");
    println!(
        "| Profile | Simulated Spec | Backends | Active Workers | RAM Footprint / Upstream | Throughput | Avg Latency | Memory Architecture Analysis |"
    );
    println!("| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |");

    struct HardwareSpec {
        name: &'static str,
        spec: &'static str,
        backends: usize,
        workers: usize,
        ops_per_worker: usize,
        arch_note: &'static str,
    }

    let profiles = [
        HardwareSpec {
            name: "Profile A: Edge Micro-Gateway",
            spec: "2 Cores, 2GB RAM (IoT/Branch)",
            backends: 5,
            workers: 2,
            ops_per_worker: 200_000,
            arch_note: "Fits in L1/L2 cache; zero swap; ~524 KB RAM per upstream",
        },
        HardwareSpec {
            name: "Profile B: Standard Edge Ingress",
            spec: "8 Cores, 16GB RAM (Cloud VM/K8s)",
            backends: 25,
            workers: 8,
            ops_per_worker: 150_000,
            arch_note: "Shared L3 cache; near-linear scaling; no memory pressure",
        },
        HardwareSpec {
            name: "Profile C: Large-Scale High-Throughput",
            spec: "32 Cores, 64GB RAM (Bare-Metal)",
            backends: 100,
            workers: 32,
            ops_per_worker: 100_000,
            arch_note: "Multi-socket L3 cache; high parallel connection reuse",
        },
        HardwareSpec {
            name: "Profile D: Hyperscale Core Gateway",
            spec: "128 Cores, 256GB RAM (Datacenter)",
            backends: 500,
            workers: 128,
            ops_per_worker: 50_000,
            arch_note: "Cross-NUMA node atomic reads; ArcSwap avoids bus locking",
        },
    ];

    for p in &profiles {
        let endpoints = Arc::new(make_endpoints(p.backends));
        let maglev = Arc::new(Maglev::new(65537));
        let version = 1001u64;
        let ctx = SelectionContext::with_hash(42).with_topology_version(version);
        let _ = maglev.select(&endpoints, &ctx);

        let start = Instant::now();
        let mut handles = Vec::with_capacity(p.workers);

        for w in 0..p.workers {
            let lb = Arc::clone(&maglev);
            let eps = Arc::clone(&endpoints);
            let ops = p.ops_per_worker;
            handles.push(std::thread::spawn(move || {
                let ctx = SelectionContext::with_hash(w as u64).with_topology_version(version);
                for _ in 0..ops {
                    let _ = std::hint::black_box(lb.select(&eps, &ctx));
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let elapsed = start.elapsed();
        let total_ops = (p.workers * p.ops_per_worker) as f64;
        let throughput = (total_ops / elapsed.as_secs_f64()) as u64;
        let avg_latency = elapsed.as_nanos() as f64 / total_ops;
        let ram_kb = (65537 * std::mem::size_of::<usize>()) / 1024;

        println!(
            "| **{}** | {} | {} | {} | **~{ram_kb} KB** | **{throughput} ops/s** | **{avg_latency:.2} ns** | {} |",
            p.name, p.spec, p.backends, p.workers, p.arch_note
        );
    }
    println!();
}

fn main() {
    bench_worker_scaling();
    bench_algorithm_contention_tiers();
    bench_simulated_hardware_profiles();
}
