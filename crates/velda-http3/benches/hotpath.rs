use bytes::{Bytes, BytesMut};
use http::header::{CONTENT_TYPE, HeaderValue, USER_AGENT};
use http::{StatusCode, Uri};
use velda_core::bench_harness::{
    BenchAllocator, measure, measure_batched, pin_to_core, print_markdown_table,
};
use velda_core::{HeaderWorkspace, HttpMethod};
use velda_http3::proto::frame::{Http3Frame, decode_frame, decode_varint_slice, encode_frame};
use velda_http3::proto::huffman::{decode_huffman, encode_huffman};
use velda_http3::proto::qpack::{decode_qpack, encode_qpack_request, encode_qpack_response};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);

    let sample_huff = b"application/json; charset=utf-8, gzip, deflate, br; q=1.0";
    let mut huff_buf = BytesMut::with_capacity(128);
    encode_huffman(sample_huff, &mut huff_buf);
    let huff_encoded = huff_buf.clone().freeze();

    let mut headers = HeaderWorkspace::empty(8);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static("velda-h3-bench/1.0"));
    headers.insert("x-request-id", HeaderValue::from_static("0123456789abcdef"));

    let uri = Uri::from_static("https://api.velda.io/api/v1/users/42?fields=name");
    let mut qpack_buf = BytesMut::with_capacity(512);
    encode_qpack_request(&HttpMethod::Get, &uri, &headers, &mut qpack_buf);
    let qpack_req = qpack_buf.clone().freeze();

    qpack_buf.clear();
    encode_qpack_response(StatusCode::OK, &headers, &mut qpack_buf);
    let qpack_resp = qpack_buf.clone().freeze();

    let data_frame = Http3Frame::Data(Bytes::from_static(&[0xAAu8; 1024]));
    let mut frame_buf = BytesMut::with_capacity(2048);
    encode_frame(&data_frame, &mut frame_buf);
    let encoded_frame = frame_buf.clone();

    let results = vec![
        measure("varint::decode_varint_slice (4-byte)", 50, 10_000, || {
            decode_varint_slice(std::hint::black_box(&[0x9d, 0x7f, 0x3e, 0x7d]))
        }),
        measure(
            "huffman::encode_huffman (57 B, reused buf)",
            50,
            5_000,
            || {
                huff_buf.clear();
                encode_huffman(sample_huff, &mut huff_buf);
                huff_buf.len()
            },
        ),
        measure("huffman::decode_huffman (57 B)", 50, 5_000, || {
            decode_huffman(&huff_encoded).unwrap()
        }),
        measure(
            "qpack::encode_qpack_request (reused buf)",
            50,
            5_000,
            || {
                qpack_buf.clear();
                encode_qpack_request(&HttpMethod::Get, &uri, &headers, &mut qpack_buf);
                qpack_buf.len()
            },
        ),
        measure("qpack::decode_qpack (request)", 50, 2_000, || {
            decode_qpack(&qpack_req).unwrap()
        }),
        measure("qpack::decode_qpack (response)", 50, 2_000, || {
            decode_qpack(&qpack_resp).unwrap()
        }),
        measure(
            "frame::encode_frame (DATA 1 KiB, reused buf)",
            50,
            5_000,
            || {
                frame_buf.clear();
                encode_frame(&data_frame, &mut frame_buf);
                frame_buf.len()
            },
        ),
        measure_batched(
            "frame::decode_frame (DATA 1 KiB)",
            50,
            2_000,
            || encoded_frame.clone(),
            |mut b| decode_frame(&mut b).unwrap().unwrap(),
        ),
    ];

    print_markdown_table("velda-http3 Hot-Path Microbenchmarks", &results);
}
