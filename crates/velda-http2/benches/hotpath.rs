use bytes::BytesMut;
use http::header::{CONTENT_TYPE, HeaderValue, USER_AGENT};
use http::{StatusCode, Uri};
use velda_core::bench_harness::{BenchAllocator, measure, pin_to_core, print_markdown_table};
use velda_core::{HeaderWorkspace, HttpMethod};
use velda_http2::headers::sanitize_workspace_headers;
use velda_http2::proto::hpack::{HpackDecoder, HpackEncoder};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);

    let mut headers = HeaderWorkspace::empty(8);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static("velda-bench/1.0"));
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer tok_123456"),
    );
    headers.insert("connection", HeaderValue::from_static("keep-alive"));
    headers.insert("te", HeaderValue::from_static("trailers"));

    let mut enc = HpackEncoder::new(4096);
    let mut dec = HpackDecoder::new(4096, 65536);
    let mut block = BytesMut::with_capacity(512);
    let uri = Uri::from_static("https://api.velda.io/api/v1/users/42?fields=name");

    enc.encode_request(&HttpMethod::Get, &uri, &headers, &mut block);
    let encoded_req = block.clone().freeze();

    block.clear();
    enc.encode_response(StatusCode::OK, &headers, &mut block);
    let encoded_resp = block.clone().freeze();

    let results = vec![
        measure("sanitize_workspace_headers (5 hdrs)", 50, 5_000, || {
            sanitize_workspace_headers(&headers)
        }),
        measure(
            "HpackEncoder::encode_request (reused buf)",
            50,
            5_000,
            || {
                block.clear();
                enc.encode_request(&HttpMethod::Get, &uri, &headers, &mut block);
                block.len()
            },
        ),
        measure(
            "HpackEncoder::encode_response (reused buf)",
            50,
            5_000,
            || {
                block.clear();
                enc.encode_response(StatusCode::OK, &headers, &mut block);
                block.len()
            },
        ),
        measure("HpackDecoder::decode (request block)", 50, 2_000, || {
            dec.decode(&encoded_req).unwrap()
        }),
        measure("HpackDecoder::decode (response block)", 50, 2_000, || {
            dec.decode(&encoded_resp).unwrap()
        }),
    ];

    print_markdown_table("velda-http2 Hot-Path Microbenchmarks", &results);
}
