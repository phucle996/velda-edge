mod common;

use std::sync::Arc;
use std::time::Instant;

use common::{
    CountingAllocator, compile_to_runtime_router, format_duration, generate_realistic_workload,
};
use velda_router::{GrpcRouteRequest, Http1RouteRequest};
use velda_sync::post_sync::route::{
    compile_routes_to_binary, parse_routes, unpack_routes_from_binary, validate_routes,
};
use velda_sync::post_sync::upstream::{
    compile_upstreams_to_binary, parse_upstreams, unpack_upstreams_from_binary, validate_upstreams,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

fn bench_pipeline_scale(scale_routes: usize, scale_upstreams: usize) {
    println!(
        "========================================================================================="
    );
    println!(
        " SCALE: {} Routes, {} Upstreams (Simulated Production Environment)",
        scale_routes, scale_upstreams
    );
    println!(
        "=========================================================================================\n"
    );

    let gen_start = Instant::now();
    let (routes_json, upstreams_json, n_routes, _n_upstreams) =
        generate_realistic_workload(scale_routes, scale_upstreams);
    let gen_time = gen_start.elapsed();
    println!(" [1. JSON Dataset Generated]");
    println!(
        "     - Routes JSON Size:    {:.2} KB",
        routes_json.len() as f64 / 1024.0
    );
    println!(
        "     - Upstreams JSON Size: {:.2} KB",
        upstreams_json.len() as f64 / 1024.0
    );
    println!("     - Generation Time:     {}", format_duration(gen_time));

    let cp_start = Instant::now();
    let mut parsed_routes = parse_routes(&routes_json).unwrap();
    let mut parsed_upstreams = parse_upstreams(&upstreams_json).unwrap();
    validate_routes(&mut parsed_routes).unwrap();
    validate_upstreams(&mut parsed_upstreams).unwrap();

    let routes_bin = compile_routes_to_binary(&parsed_routes, 1, [0; 32]).unwrap();
    let upstreams_bin = compile_upstreams_to_binary(&parsed_upstreams, 1, [0; 32]).unwrap();
    let cp_time = cp_start.elapsed();

    println!("\n [2. Control Plane JSON -> .bin Compilation]");
    println!(
        "     - Routes .bin Size:    {:.2} KB (ratio: {:.1}% vs JSON)",
        routes_bin.len() as f64 / 1024.0,
        (routes_bin.len() as f64 / routes_json.len() as f64) * 100.0
    );
    println!(
        "     - Upstreams .bin Size: {:.2} KB (ratio: {:.1}% vs JSON)",
        upstreams_bin.len() as f64 / 1024.0,
        (upstreams_bin.len() as f64 / upstreams_json.len() as f64) * 100.0
    );
    println!("     - Compilation Time:    {}", format_duration(cp_time));

    let dp_ingest_start = Instant::now();
    let (_hdr_r, unpacked_routes) = unpack_routes_from_binary(&routes_bin).unwrap();
    let (_hdr_u, unpacked_upstreams) = unpack_upstreams_from_binary(&upstreams_bin).unwrap();
    let dp_ingest_time = dp_ingest_start.elapsed();

    let total_bin_bytes = routes_bin.len() + upstreams_bin.len();
    let ingest_throughput_mbs =
        (total_bin_bytes as f64 / (1024.0 * 1024.0)) / dp_ingest_time.as_secs_f64();

    println!("\n [3. Data Plane .bin Ingestion into RAM (Header Verification + Unpack)]");
    println!(
        "     - Total Binary Data:   {:.2} KB",
        total_bin_bytes as f64 / 1024.0
    );
    println!(
        "     - Ingestion Time:      {}",
        format_duration(dp_ingest_time)
    );
    println!(
        "     - Ingest Throughput:   {:.2} MB/s",
        ingest_throughput_mbs
    );

    let router_build_start = Instant::now();
    let router = compile_to_runtime_router(&unpacked_routes, &unpacked_upstreams).unwrap();
    let router_build_time = router_build_start.elapsed();

    println!("\n [4. Runtime In-Memory Router Compilation]");
    println!(
        "     - Arena Build:         {}",
        format_duration(router_build_time)
    );
    println!("     - Status:              Ready for request serving hot-path");

    println!("\n [5. Hot-Path Request Serving Latency & Zero-Allocation (1,000,000 requests)]");
    println!("| Target Scenario | Tested Target | Latency / op | Allocs / op | Throughput |");
    println!("| :--- | :--- | :--- | :--- | :--- |");

    let iters = 1_000_000;

    let mid_prefix_idx = (n_routes / 10) * 2;
    let test_prefix_path = format!("/api/v1/service_{mid_prefix_idx:04}/orders/items/42");
    let req_prefix = Http1RouteRequest::new(&test_prefix_path);

    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let r = router.route_http1(velda_core::fnv1a_hash_32("https-in"), &req_prefix);
        let _ = std::hint::black_box(r);
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    println!(
        "| **HTTP Prefix Hit** | `{}` | **{:.2} ns** | **{:.2}** | {} ops/s |",
        test_prefix_path,
        elapsed.as_nanos() as f64 / iters as f64,
        allocs as f64 / iters as f64,
        (iters as f64 / elapsed.as_secs_f64()) as u64
    );

    let mid_exact_idx = 5;
    let test_exact_path = format!("/endpoints/action_{mid_exact_idx:04}/exec");
    let req_exact = Http1RouteRequest::new(&test_exact_path).with_host("api.example.com");

    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let r = router.route_http1(velda_core::fnv1a_hash_32("https-in"), &req_exact);
        let _ = std::hint::black_box(r);
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    println!(
        "| **HTTP Exact Hit** | `{}` | **{:.2} ns** | **{:.2}** | {} ops/s |",
        test_exact_path,
        elapsed.as_nanos() as f64 / iters as f64,
        allocs as f64 / iters as f64,
        (iters as f64 / elapsed.as_secs_f64()) as u64
    );

    let test_miss_path = "/unknown/nonexistent/endpoint/404";
    let req_miss = Http1RouteRequest::new(test_miss_path);

    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let r = router.route_http1(velda_core::fnv1a_hash_32("https-in"), &req_miss);
        let _ = std::hint::black_box(r);
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    println!(
        "| **HTTP Miss (None)** | `{}` | **{:.2} ns** | **{:.2}** | {} ops/s |",
        test_miss_path,
        elapsed.as_nanos() as f64 / iters as f64,
        allocs as f64 / iters as f64,
        (iters as f64 / elapsed.as_secs_f64()) as u64
    );

    let mid_grpc_idx = 7;
    let test_grpc_service = format!("service.v1.Service_{mid_grpc_idx:04}");
    let req_grpc = GrpcRouteRequest::new(&test_grpc_service, None);

    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let r = router.route_grpc(velda_core::fnv1a_hash_32("https-in"), &req_grpc);
        let _ = std::hint::black_box(r);
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    println!(
        "| **gRPC Service Hit** | `{}` | **{:.2} ns** | **{:.2}** | {} ops/s |",
        test_grpc_service,
        elapsed.as_nanos() as f64 / iters as f64,
        allocs as f64 / iters as f64,
        (iters as f64 / elapsed.as_secs_f64()) as u64
    );

    ALLOCATOR.reset();
    let start = Instant::now();
    for _ in 0..iters {
        let r = router
            .route_udp(velda_core::fnv1a_hash_32("l4-in-9"))
            .unwrap();
        let _ = std::hint::black_box(r.id);
    }
    let elapsed = start.elapsed();
    let (allocs, _) = ALLOCATOR.snapshot();
    println!(
        "| **L4 UDP RoundRobin** | `udp-in:53` | **{:.2} ns** | **{:.2}** | {} ops/s |",
        elapsed.as_nanos() as f64 / iters as f64,
        allocs as f64 / iters as f64,
        (iters as f64 / elapsed.as_secs_f64()) as u64
    );

    let router_arc = Arc::new(router);
    let workers = 128;
    let ops_per_worker = 100_000;
    let barrier = Arc::new(std::sync::Barrier::new(workers + 1));
    let mut handles = Vec::with_capacity(workers);

    for w in 0..workers {
        let r = Arc::clone(&router_arc);
        let b = Arc::clone(&barrier);
        let p_path = test_prefix_path.clone();
        let e_path = test_exact_path.clone();
        let g_srv = test_grpc_service.clone();

        handles.push(std::thread::spawn(move || {
            b.wait();
            for i in 0..ops_per_worker {
                match (i + w) % 4 {
                    0 => {
                        let req = Http1RouteRequest::new(&p_path);
                        let _ = std::hint::black_box(
                            r.route_http1(velda_core::fnv1a_hash_32("https-in"), &req),
                        );
                    }
                    1 => {
                        let req = Http1RouteRequest::new(&e_path).with_host("api.example.com");
                        let _ = std::hint::black_box(
                            r.route_http1(velda_core::fnv1a_hash_32("https-in"), &req),
                        );
                    }
                    2 => {
                        let req = GrpcRouteRequest::new(&g_srv, None);
                        let _ = std::hint::black_box(
                            r.route_grpc(velda_core::fnv1a_hash_32("https-in"), &req),
                        );
                    }
                    _ => {
                        if let Some(route) = r.route_udp(velda_core::fnv1a_hash_32("l4-in-9")) {
                            let _ = std::hint::black_box(route.id);
                        }
                    }
                }
            }
        }));
    }

    barrier.wait();
    let mc_start = Instant::now();
    for h in handles {
        h.join().unwrap();
    }
    let mc_elapsed = mc_start.elapsed();
    let total_ops = (workers as u64) * (ops_per_worker as u64);
    let agg_m_ops = (total_ops as f64 / mc_elapsed.as_secs_f64()) / 1_000_000.0;
    let avg_ns = mc_elapsed.as_nanos() as f64 / total_ops as f64;

    println!("\n [6. Multicore Concurrency Throughput (128 Workers)]");
    println!("     - Aggregate Throughput: **{:.2} M ops/s**", agg_m_ops);
    println!("     - Average Op Latency:   **{:.2} ns**", avg_ns);
    println!("     - Total Operations:     {}", total_ops);
    println!(
        "     - Wall Clock Duration:  {}\n\n",
        format_duration(mc_elapsed)
    );
}

fn main() {
    println!(
        "\n#########################################################################################"
    );
    println!("# VELDA EDGE: END-TO-END LARGE DATASET & BINARY INGEST ROUTER BENCHMARK SUITE");
    println!(
        "#########################################################################################\n"
    );

    bench_pipeline_scale(500, 100);
    bench_pipeline_scale(2_500, 500);
    bench_pipeline_scale(5_000, 1_000);
}
