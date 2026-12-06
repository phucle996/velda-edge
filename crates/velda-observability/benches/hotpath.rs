use velda_core::InternalStatus;
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::lut::PipeKind;
use velda_observability::{
    EvictionReason, MetricsSnapshot, MetricsStore, StreamCompletion, set_current_worker_lane,
};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);
    set_current_worker_lane(0);

    let store = MetricsStore::with_cores(6);
    let completion =
        StreamCompletion::new(InternalStatus::Completed, 256, 4096, 2_500_000, 800_000);

    store.record_stream_completion(PipeKind::BufferedH1H1, completion);
    let prev = store.snapshot();

    let results = vec![
        measure(
            "MetricsStore::record_stream_completion (H1->H1)",
            50,
            10_000,
            || store.record_stream_completion(PipeKind::BufferedH1H1, completion),
        ),
        measure(
            "MetricsStore::record_stream_completion (H2->H1)",
            50,
            10_000,
            || store.record_stream_completion(PipeKind::ServerStreamH2H1, completion),
        ),
        measure("MetricsStore::pool_hit", 50, 10_000, || {
            store.pool().record_hit();
        }),
        measure("MetricsStore::pool_eviction", 50, 10_000, || {
            store
                .pool()
                .record_eviction(EvictionReason::IdleTimeout, 5_000_000_000);
        }),
        measure("MetricsStore::snapshot (6 cores)", 50, 1_000, || {
            store.snapshot()
        }),
        measure("MetricsSnapshot::delta_since", 50, 2_000, || {
            let cur = store.snapshot();
            MetricsSnapshot::delta_since(&cur, &prev)
        }),
    ];

    print_markdown_table("velda-observability Hot-Path Microbenchmarks", &results);
}
