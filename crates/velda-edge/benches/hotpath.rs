use velda_core::StreamingMode;
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::fnv1a_hash_32;
use velda_edge::runtime::pipeline::PipelineTable;
use velda_edge::runtime::{Runtime, new_shared_runtime};
use velda_sync::domain::listener::{
    ListenerApplicationConfig, ListenerConfig, ListenerTelemetrySamplingConfig, ListenerTlsConfig,
    ListenerTransportConfig,
};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn make_listeners(count: usize) -> Vec<ListenerConfig> {
    (0..count)
        .map(|i| {
            let (transport, app) = match i % 4 {
                0 => ("tcp", "http"),
                1 => ("tcp", "grpc"),
                2 => ("udp", "http3"),
                _ => ("tcp", "raw"),
            };
            ListenerConfig {
                id: format!("listener-{i:04}"),
                address: format!("127.0.0.1:{}", 10_000 + (i % 50_000)),
                transport: ListenerTransportConfig {
                    protocol: transport.into(),
                },
                application: ListenerApplicationConfig {
                    protocol: app.into(),
                    streaming: StreamingMode::DISABLED,
                },
                tls: ListenerTlsConfig {
                    enabled: i % 2 == 0,
                },
                http1: None,
                http2: None,
                grpc: None,
                http3: None,
                raw: None,
                ai: None,
                telemetry_sampling: (app != "raw")
                    .then_some(ListenerTelemetrySamplingConfig { rate: 0.01 }),
                xdp: None,
            }
        })
        .collect()
}

fn main() {
    pin_to_core(0);

    let shared = new_shared_runtime(Runtime::empty());
    let listeners = make_listeners(128);
    let table = PipelineTable::build(&listeners).unwrap();

    let id_http = fnv1a_hash_32("listener-0064");
    let id_grpc = fnv1a_hash_32("listener-0065");
    let id_h3 = fnv1a_hash_32("listener-0066");
    let id_miss = fnv1a_hash_32("listener-missing");

    let results = vec![
        measure(
            "SharedRuntime::load (ArcSwap lock-free)",
            50,
            10_000,
            || {
                let g = shared.load();
                g.revision
            },
        ),
        measure(
            "PipelineTable::tcp_pipeline (HTTP hit, N=128)",
            50,
            10_000,
            || table.tcp_pipeline(id_http).is_some(),
        ),
        measure(
            "PipelineTable::tcp_pipeline (gRPC hit, N=128)",
            50,
            10_000,
            || table.tcp_pipeline(id_grpc).is_some(),
        ),
        measure(
            "PipelineTable::udp_pipeline (HTTP/3 hit, N=128)",
            50,
            10_000,
            || table.udp_pipeline(id_h3).is_some(),
        ),
        measure(
            "PipelineTable::tcp_pipeline (miss, N=128)",
            50,
            10_000,
            || table.tcp_pipeline(id_miss).is_some(),
        ),
    ];

    print_markdown_table("velda-edge Runtime Hot-Path Microbenchmarks", &results);
}
