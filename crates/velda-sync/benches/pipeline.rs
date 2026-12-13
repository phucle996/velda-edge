use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_sync::domain::route::{
    RouteConfig, RouteMatch, RouteTimeouts, RoutesFile, compile_routes_to_binary, parse_routes,
    unpack_routes_from_binary, validate_routes,
};
use velda_sync::domain::upstream::{
    EndpointConfig, LoadBalancerConfig, UpstreamConfig, UpstreamProtocolConfig, UpstreamTimeouts,
    UpstreamsFile, compile_upstreams_to_binary, parse_upstreams, unpack_upstreams_from_binary,
    validate_upstreams,
};
use velda_sync::pre_sync::decompress_payload;

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn sample_routes_json(count: usize) -> Vec<u8> {
    let routes: Vec<RouteConfig> = (0..count)
        .map(|i| RouteConfig {
            id: format!("route-{i:04}"),
            kind: "l7".into(),
            listener: "web-in".into(),
            match_rule: RouteMatch {
                host: Some("api.velda.io".into()),
                path_prefix: Some(format!("/api/v1/svc-{i:04}")),
                ..Default::default()
            },
            timeouts: RouteTimeouts {
                downstream_idle_ms: Some(30_000),
            },
            upstream: format!("up-{:03}", i % 64),
            container: String::new(),
            etp: String::new(),
            session_affinity: None,
            plugins: vec![],
            phase_plugins: Default::default(),
        })
        .collect();
    serde_json::to_vec(&RoutesFile {
        schema_version: 1,
        routes,
    })
    .unwrap()
}

fn sample_upstreams_json(count: usize) -> Vec<u8> {
    let upstreams: Vec<UpstreamConfig> = (0..count)
        .map(|i| UpstreamConfig {
            id: format!("up-{i:03}"),
            mode: "endpoints".into(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".into(),
                application: "http1".into(),
                streaming: velda_core::StreamingMode::DISABLED,
            },
            target: None,
            resolver: None,
            endpoints: vec![
                EndpointConfig {
                    address: format!("10.0.{}.{}:8080", (i / 250) % 255, (i % 250) + 1),
                    weight: 100,
                },
                EndpointConfig {
                    address: format!("10.1.{}.{}:8080", (i / 250) % 255, (i % 250) + 1),
                    weight: 100,
                },
            ],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
            },
            timeouts: UpstreamTimeouts {
                connect_ms: 500,
                request_ms: Some(5000),
                idle_ms: 30_000,
            },
            health_check: None,
            tls: None,
            pool: None,
            buffer: None,
        })
        .collect();
    serde_json::to_vec(&UpstreamsFile {
        schema_version: 1,
        upstreams,
    })
    .unwrap()
}

fn main() {
    pin_to_core(0);

    let routes_json = sample_routes_json(1_000);
    let upstreams_json = sample_upstreams_json(200);

    let zstd_routes = zstd::bulk::compress(&routes_json, 3).unwrap();
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&routes_json).unwrap();
    let gzip_routes = gz.finish().unwrap();

    let mut parsed_routes = parse_routes(&routes_json).unwrap();
    validate_routes(&mut parsed_routes).unwrap();
    let routes_bin = compile_routes_to_binary(&parsed_routes, 42, [0xAAu8; 32]).unwrap();

    let mut parsed_upstreams = parse_upstreams(&upstreams_json).unwrap();
    validate_upstreams(&mut parsed_upstreams).unwrap();
    let upstreams_bin = compile_upstreams_to_binary(&parsed_upstreams, 42, [0xBBu8; 32]).unwrap();

    let results = vec![
        measure(
            format!(
                "pre_sync::decompress zstd ({} KiB raw)",
                routes_json.len() / 1024
            ),
            30,
            20,
            || decompress_payload(&zstd_routes).unwrap().len(),
        ),
        measure(
            format!(
                "pre_sync::decompress gzip ({} KiB raw)",
                routes_json.len() / 1024
            ),
            30,
            20,
            || decompress_payload(&gzip_routes).unwrap().len(),
        ),
        measure(
            format!("SHA-256 integrity ({} KiB)", routes_json.len() / 1024),
            40,
            50,
            || Sha256::digest(&routes_json),
        ),
        measure("domain::route parse+validate (1,000 routes)", 25, 5, || {
            let mut r = parse_routes(&routes_json).unwrap();
            validate_routes(&mut r).unwrap();
            r.len()
        }),
        measure(
            "domain::route compile VLDA .bin (1,000 routes)",
            30,
            10,
            || {
                compile_routes_to_binary(&parsed_routes, 42, [0xAAu8; 32])
                    .unwrap()
                    .len()
            },
        ),
        measure(
            "domain::route unpack VLDA .bin (1,000 routes)",
            30,
            10,
            || unpack_routes_from_binary(&routes_bin).unwrap().1.len(),
        ),
        measure(
            "domain::upstream parse+validate (200 upstreams)",
            25,
            5,
            || {
                let mut u = parse_upstreams(&upstreams_json).unwrap();
                validate_upstreams(&mut u).unwrap();
                u.len()
            },
        ),
        measure(
            "domain::upstream unpack VLDA .bin (200 upstreams)",
            30,
            20,
            || {
                unpack_upstreams_from_binary(&upstreams_bin)
                    .unwrap()
                    .1
                    .len()
            },
        ),
    ];

    print_markdown_table("velda-sync Pipeline Microbenchmarks", &results);
}
