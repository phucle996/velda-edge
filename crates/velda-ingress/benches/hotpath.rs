use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_ingress::{IngressBinding, next_connection_id};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);

    let ip = velda_core::lut::ip::v4_to_u128(u32::from_be_bytes([127, 0, 0, 1]));
    let port_be = 443u16.to_be();

    let results = vec![
        measure(
            "next_connection_id() atomic monotonic",
            50,
            10_000,
            next_connection_id,
        ),
        measure(
            "IngressBinding::from_transport (TCP TLS)",
            50,
            5_000,
            || IngressBinding::from_transport("web-in", ip, port_be, "tcp", true).unwrap(),
        ),
        measure(
            "IngressBinding::from_transport (UDP QUIC)",
            50,
            5_000,
            || IngressBinding::from_transport("h3-in", ip, port_be, "udp", true).unwrap(),
        ),
    ];

    print_markdown_table("velda-ingress Hot-Path Microbenchmarks", &results);
}
