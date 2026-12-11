use bytes::{Bytes, BytesMut};
use http::header::{CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, StatusCode, Uri, Version};
use velda_core::bench_harness::{
    BenchAllocator, measure, measure_batched, pin_to_core, print_markdown_table,
};
use velda_core::{Body, HeaderWorkspace, HttpMethod};
use velda_http1::client::request::encode_request_head;
use velda_http1::client::response::decode_response;
use velda_http1::config::Http1Config;
use velda_http1::server::request::decode_request;
use velda_http1::server::response::{Http1ServerResponse, encode_response};

#[global_allocator]
static ALLOC: BenchAllocator = BenchAllocator;

fn main() {
    pin_to_core(0);

    let cfg = Http1Config::from_hardware(4, 4 * 1024 * 1024 * 1024);

    let raw_get_small: &[u8] = b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let raw_get_rest: &[u8] = b"GET /api/v1/users/98765/profile?fields=id,name,role HTTP/1.1\r\nHost: api.velda.io\r\nUser-Agent: curl/8.5.0\r\nAccept: application/json\r\nAuthorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig\r\nX-Request-ID: req_01HV8Z99\r\nConnection: keep-alive\r\n\r\n";
    let mut raw_post_1k = b"POST /api/v1/orders HTTP/1.1\r\nHost: api.velda.io\r\nContent-Type: application/json\r\nContent-Length: 1024\r\n\r\n".to_vec();
    raw_post_1k.extend_from_slice(&[b'a'; 1024]);

    let mut raw_resp_1k = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nServer: velda\r\nContent-Length: 1024\r\n\r\n".to_vec();
    raw_resp_1k.extend_from_slice(&[b'x'; 1024]);

    let mut req_headers = HeaderWorkspace::empty(8);
    req_headers.insert("host", HeaderValue::from_static("api.velda.io"));
    req_headers.insert(USER_AGENT, HeaderValue::from_static("velda-edge/1.0"));
    req_headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    req_headers.insert("x-forwarded-for", HeaderValue::from_static("10.0.1.42"));
    let uri = Uri::from_static("/api/v1/users/42?fields=name");

    let mut resp_headers = HeaderWorkspace::empty(8);
    resp_headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    resp_headers.insert(
        "x-request-id",
        HeaderValue::from_static("0123456789abcdef0123456789abcdef"),
    );
    let resp_1k = Http1ServerResponse::new(
        StatusCode::OK,
        Version::HTTP_11,
        resp_headers,
        Body::Bytes(Bytes::from_static(&[b'x'; 1024])),
    );

    let mut enc_buf = BytesMut::with_capacity(8192);

    let results = vec![
        measure_batched(
            "decode_request (GET / 2 hdrs)",
            50,
            1_000,
            || BytesMut::from(raw_get_small),
            |mut buf| decode_request(&mut buf, &cfg).unwrap().unwrap(),
        ),
        measure_batched(
            "decode_request (REST GET 6 hdrs)",
            50,
            1_000,
            || BytesMut::from(raw_get_rest),
            |mut buf| decode_request(&mut buf, &cfg).unwrap().unwrap(),
        ),
        measure_batched(
            "decode_request (POST 1 KiB body)",
            50,
            1_000,
            || BytesMut::from(raw_post_1k.as_slice()),
            |mut buf| decode_request(&mut buf, &cfg).unwrap().unwrap(),
        ),
        measure("encode_request_head (reused buf)", 50, 5_000, || {
            enc_buf.clear();
            encode_request_head(&HttpMethod::Get, &uri, &req_headers, None, &mut enc_buf);
            enc_buf.len()
        }),
        measure(
            "encode_response (200 OK + 1 KiB body, reused buf)",
            50,
            5_000,
            || {
                enc_buf.clear();
                encode_response(&resp_1k, &mut enc_buf);
                enc_buf.len()
            },
        ),
        measure_batched(
            "decode_response (200 OK + 1 KiB body)",
            50,
            1_000,
            || BytesMut::from(raw_resp_1k.as_slice()),
            |mut buf| decode_response(&mut buf, &cfg).unwrap().unwrap(),
        ),
    ];

    print_markdown_table("velda-http1 Hot-Path Microbenchmarks", &results);
}
