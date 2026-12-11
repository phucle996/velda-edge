use http::HeaderValue;
use velda_core::bench_harness::{
    BenchAllocator, measure, measure_batched, pin_to_core, print_markdown_table,
};
use velda_core::clock::{coarse_millis, init_clock};
use velda_core::memory::{ArenaConfig, FLAG_LOCAL, MemoryArena, PAGE_SIZE};
use velda_core::request_id::{format_hex32_bytes, next_request_id};
use velda_core::{HeaderKey, HeaderWorkspace, fnv1a_hash_32};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

const K_HOST: HeaderKey = HeaderKey::from_static("host");
const K_AUTH: HeaderKey = HeaderKey::from_static("authorization");
const K_CT: HeaderKey = HeaderKey::from_static("content-type");
const K_XFF: HeaderKey = HeaderKey::from_static("x-forwarded-for");

fn main() {
    pin_to_core(0);
    init_clock();

    let mut results = Vec::new();

    results.push(measure("clock::coarse_millis()", 50, 10_000, coarse_millis));
    results.push(measure("fnv1a_hash_32(24B)", 50, 10_000, || {
        fnv1a_hash_32(std::hint::black_box("api.velda.io/v1/users/42"))
    }));
    results.push(measure(
        "request_id::format_hex32_bytes (SIMD)",
        50,
        10_000,
        || {
            format_hex32_bytes(
                std::hint::black_box(1_710_000_000_123_456_789),
                std::hint::black_box(0x0123_4567_89ab_cdef),
            )
        },
    ));
    results.push(measure("request_id::next_request_id", 50, 5_000, || {
        next_request_id(1_710_000_000_123_456_789)
    }));

    let mut ws = HeaderWorkspace::empty(16);
    ws.insert("host", HeaderValue::from_static("api.velda.io"));
    ws.insert("user-agent", HeaderValue::from_static("curl/8.5.0"));
    ws.insert("accept", HeaderValue::from_static("application/json"));
    ws.insert(
        "authorization",
        HeaderValue::from_static("Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig"),
    );
    ws.insert("content-type", HeaderValue::from_static("application/json"));
    ws.insert("x-forwarded-for", HeaderValue::from_static("10.0.1.42"));
    ws.insert(
        "x-request-id",
        HeaderValue::from_static("0123456789abcdef0123456789abcdef"),
    );
    ws.insert("connection", HeaderValue::from_static("keep-alive"));

    results.push(measure(
        "HeaderWorkspace::get_prehashed (8 hdrs, hit)",
        50,
        10_000,
        || ws.get_prehashed(&K_AUTH).map(|v| v.len()),
    ));
    results.push(measure(
        "HeaderWorkspace::get (8 hdrs, str hit)",
        50,
        10_000,
        || ws.get("x-forwarded-for").map(|v| v.len()),
    ));
    results.push(measure(
        "HeaderWorkspace::get_prehashed (miss)",
        50,
        10_000,
        || {
            ws.get_prehashed(&HeaderKey::from_static("x-missing-hdr"))
                .is_some()
        },
    ));
    results.push(measure_batched(
        "HeaderWorkspace::clear + 4 inserts (reused)",
        40,
        2_000,
        || HeaderWorkspace::empty(16),
        |mut h| {
            h.clear();
            h.insert_prehashed(&K_HOST, HeaderValue::from_static("api.velda.io"));
            h.insert_prehashed(&K_AUTH, HeaderValue::from_static("Bearer tok"));
            h.insert_prehashed(&K_CT, HeaderValue::from_static("application/json"));
            h.insert_prehashed(&K_XFF, HeaderValue::from_static("10.0.0.1"));
            h
        },
    ));

    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 32 * 1024 * 1024,
        ready_low_watermark_pages: 256,
        commit_stride_pages: 512,
        num_lanes: 4,
    });
    let owner = arena.register_owner("bench");
    let _ = arena.maintain_ready_reserve();

    results.push(measure(
        "MemoryArena::acquire+drop (1 page = 4 KiB)",
        50,
        2_000,
        || {
            let reg = arena.acquire(owner, 1, FLAG_LOCAL).unwrap();
            let len = reg.len_bytes();
            drop(reg);
            len
        },
    ));
    results.push(measure(
        "MemoryArena::acquire+drop (16 pages = 64 KiB)",
        50,
        1_000,
        || {
            let reg = arena.acquire(owner, 65536 / PAGE_SIZE, FLAG_LOCAL).unwrap();
            let len = reg.len_bytes();
            drop(reg);
            len
        },
    ));
    results.push(measure(
        "MemoryArena::enter_read_epoch+drop",
        50,
        10_000,
        || {
            let g = arena.enter_read_epoch(0);
            drop(g);
        },
    ));

    print_markdown_table("velda-core Hot-Path Microbenchmarks", &results);
}
