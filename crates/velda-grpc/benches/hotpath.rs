use bytes::BytesMut;
use velda_core::bench_harness::{
    BenchAllocator, measure, measure_batched, pin_to_core, print_markdown_table,
};
use velda_grpc::frame::{decode_grpc_frame, encode_grpc_frame};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);

    let p64 = [0xABu8; 64];
    let p1k = [0xABu8; 1024];
    let p64k = vec![0xABu8; 65536];

    let mut enc_buf = BytesMut::with_capacity(70_000);
    encode_grpc_frame(&p64, false, &mut enc_buf);
    let wire64 = enc_buf.clone();

    enc_buf.clear();
    encode_grpc_frame(&p1k, false, &mut enc_buf);
    let wire1k = enc_buf.clone();

    enc_buf.clear();
    encode_grpc_frame(&p64k, false, &mut enc_buf);
    let wire64k = enc_buf.clone();

    let results = vec![
        measure("encode_grpc_frame (64 B, reused buf)", 50, 10_000, || {
            enc_buf.clear();
            encode_grpc_frame(&p64, false, &mut enc_buf);
            enc_buf.len()
        }),
        measure("encode_grpc_frame (1 KiB, reused buf)", 50, 5_000, || {
            enc_buf.clear();
            encode_grpc_frame(&p1k, false, &mut enc_buf);
            enc_buf.len()
        }),
        measure("encode_grpc_frame (64 KiB, reused buf)", 50, 500, || {
            enc_buf.clear();
            encode_grpc_frame(&p64k, false, &mut enc_buf);
            enc_buf.len()
        }),
        measure_batched(
            "decode_grpc_frame (64 B)",
            50,
            2_000,
            || wire64.clone(),
            |mut b| decode_grpc_frame(&mut b).unwrap().unwrap(),
        ),
        measure_batched(
            "decode_grpc_frame (1 KiB)",
            50,
            2_000,
            || wire1k.clone(),
            |mut b| decode_grpc_frame(&mut b).unwrap().unwrap(),
        ),
        measure_batched(
            "decode_grpc_frame (64 KiB)",
            50,
            200,
            || wire64k.clone(),
            |mut b| decode_grpc_frame(&mut b).unwrap().unwrap(),
        ),
    ];

    print_markdown_table("velda-grpc Hot-Path Microbenchmarks", &results);
}
