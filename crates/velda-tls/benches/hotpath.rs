use std::sync::Arc;

use rcgen::generate_simple_self_signed;
use rustls::ServerConfig;
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_tls::{ServerTlsConfig, SniConfigResolver};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn build_sni_table(count: usize) -> SniConfigResolver {
    let ck = generate_simple_self_signed(vec!["default.velda.io".into()]).unwrap();
    let cfg = ServerTlsConfig {
        sni: vec!["default.velda.io".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into(), "http/1.1".into()],
        cert_pem: ck.cert.pem(),
        key_pem: ck.signing_key.serialize_pem(),
        client_ca_pem: None,
    };
    let default_cfg: Arc<ServerConfig> = ServerTlsConfig::build(&[cfg]).unwrap();
    let mut resolver = SniConfigResolver::new(Arc::clone(&default_cfg));

    let mut exact = Vec::with_capacity(count);
    let mut wildcards = Vec::with_capacity(count);
    for i in 0..count {
        exact.push(format!("svc-{i:04}.velda.io"));
        wildcards.push(format!("*.cluster-{i:04}.internal"));
    }
    resolver.add_config(&exact, Arc::clone(&default_cfg));
    resolver.add_config(&wildcards, default_cfg);
    resolver
}

fn main() {
    pin_to_core(0);

    let mut results = Vec::new();
    for &n in &[100usize, 1_000] {
        let resolver = build_sni_table(n);
        let exact_sni = format!("svc-{:04}.velda.io", n / 2);
        let wild_sni = format!("api.cluster-{:04}.internal", n / 2);

        results.push(measure(
            format!("SniConfigResolver::lookup exact (N={n})"),
            50,
            10_000,
            || resolver.lookup(&exact_sni).is_some(),
        ));
        results.push(measure(
            format!("SniConfigResolver::lookup wildcard (N={n})"),
            50,
            10_000,
            || resolver.lookup(&wild_sni).is_some(),
        ));
        results.push(measure(
            format!("SniConfigResolver::lookup miss (N={n})"),
            50,
            10_000,
            || resolver.lookup("unknown.attacker.invalid").is_some(),
        ));
    }

    print_markdown_table("velda-tls Hot-Path Microbenchmarks", &results);
}
