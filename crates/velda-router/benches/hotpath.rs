use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::fnv1a_hash_32;
use velda_router::{
    GrpcRoute, GrpcRouteRequest, Http1Route, Http1RouteRequest, Router, RouterBuilder, TcpRoute,
    UdpRoute,
};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn build_router(http_routes: usize, grpc_routes: usize) -> (Router, u32, u32, u32, u32) {
    let l_http = fnv1a_hash_32("https-in");
    let l_grpc = fnv1a_hash_32("grpc-in");
    let l_tcp = fnv1a_hash_32("tcp-in");
    let l_udp = fnv1a_hash_32("udp-in");

    let mut b = RouterBuilder::new()
        .add_tcp_route(TcpRoute::new(1, l_tcp, 1))
        .add_udp_route(UdpRoute::new(2, l_udp, 2));

    for i in 0..http_routes {
        let id = (i as u16).wrapping_add(10);
        if i % 3 == 0 {
            b = b.add_http1_route(
                Http1Route::new_exact(id, l_http, format!("/endpoints/action_{i:04}/exec"))
                    .with_host("api.velda.io"),
            );
        } else if i % 3 == 1 {
            b = b.add_http1_route(
                Http1Route::new(id, l_http, format!("/api/v1/svc_{i:04}/")).with_host("*.velda.io"),
            );
        } else {
            b = b.add_http1_route(
                Http1Route::new(id, l_http, format!("/public/v2/res_{i:04}")).with_method("GET"),
            );
        }
    }

    for i in 0..grpc_routes {
        let id = (i as u16).wrapping_add(20_000);
        b = b.add_grpc_route(
            GrpcRoute::new(id, l_grpc, format!("velda.svc_{i:03}.Service"))
                .with_method("Invoke")
                .with_authority("grpc.velda.io"),
        );
    }

    (b.build().unwrap(), l_http, l_grpc, l_tcp, l_udp)
}

fn main() {
    pin_to_core(0);
    let mut results = Vec::new();

    for &n in &[100usize, 1_000, 5_000] {
        let (router, l_http, l_grpc, l_tcp, l_udp) = build_router(n, (n / 10).max(20));

        if n == 1_000 {
            results.push(measure("L4 TCP lookup (N=1,000)", 50, 10_000, || {
                router.route_tcp(l_tcp).map(|r| r.id)
            }));
            results.push(measure("L4 UDP lookup (N=1,000)", 50, 10_000, || {
                router.route_udp(l_udp).map(|r| r.id)
            }));
        }

        let exact_path = format!("/endpoints/action_{:04}/exec", (n / 2) - ((n / 2) % 3));
        let req_exact = Http1RouteRequest::new(&exact_path).with_host("api.velda.io");
        results.push(measure(
            format!("HTTP Exact+Host hit (N={n})"),
            50,
            5_000,
            || router.route_http1(l_http, &req_exact).map(|r| r.id),
        ));

        let mid_prefix = (n / 2) - ((n / 2) % 3) + 1;
        let prefix_path = format!("/api/v1/svc_{mid_prefix:04}/orders/42");
        let req_prefix = Http1RouteRequest::new(&prefix_path).with_host("eu.velda.io");
        results.push(measure(
            format!("HTTP Prefix+WildcardHost hit (N={n})"),
            50,
            5_000,
            || router.route_http1(l_http, &req_prefix).map(|r| r.id),
        ));

        let req_miss = Http1RouteRequest::new("/nonexistent/404/path").with_host("unknown.test");
        results.push(measure(format!("HTTP Miss (N={n})"), 50, 5_000, || {
            router.route_http1(l_http, &req_miss).map(|r| r.id)
        }));

        if n == 1_000 {
            let grpc_req =
                GrpcRouteRequest::from_path("/velda.svc_050.Service/Invoke", Some("grpc.velda.io"))
                    .unwrap();
            results.push(measure(
                "gRPC Service+Method+Auth hit (N=100)",
                50,
                5_000,
                || router.route_grpc(l_grpc, &grpc_req).map(|r| r.id),
            ));
        }
    }

    print_markdown_table("velda-router Hot-Path Microbenchmarks", &results);
}
