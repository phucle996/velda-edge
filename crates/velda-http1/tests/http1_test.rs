use bytes::{Buf, BytesMut};
use http::{Method, StatusCode, Uri, Version};
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
use tokio::net::TcpListener;
use velda_core::{Body, HeaderWorkspace};
use velda_http1::client::request::send_request_parts;
use velda_http1::client::response::{decode_response, decode_response_head};
use velda_http1::config::Http1Config;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::{
    Http1BodyFraming, Http1ServerRequest, decode_body, decode_request, decode_request_head,
};
use velda_http1::server::response::{
    Http1ServerResponse, Http1ServerResponseHead, encode_response,
};
use velda_http1::wire::{
    parse_chunked_body, parse_single_chunk, send_chunk, send_chunked_end, send_coalesced_chunks,
};

const TEST_CONFIG: Http1Config = Http1Config::from_hardware(4, 4 * 1024 * 1024 * 1024);

#[tokio::test]
async fn client_server_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 1024];
        let n = sock.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("GET /health"));
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
            .await
            .unwrap();
    });

    let req = Http1ServerRequest::new(
        Method::GET,
        Uri::from_static("http://localhost/health"),
        Version::HTTP_11,
        HeaderWorkspace::empty(0),
        Body::Empty,
    );

    let mut stream = tokio::net::TcpStream::connect(backend_addr).await.unwrap();
    let mut write_buf = BytesMut::with_capacity(1024);
    send_request_parts(
        &req.method,
        &req.uri,
        &req.headers,
        &req.body,
        &mut stream,
        &mut write_buf,
    )
    .await
    .unwrap();
    let mut read_buf = BytesMut::with_capacity(4096);
    let resp = loop {
        let n = stream.read_buf(&mut read_buf).await.unwrap();
        assert!(n > 0);
        if let Some(resp) = decode_response(&mut read_buf, &TEST_CONFIG).unwrap() {
            break resp;
        }
    };
    assert_eq!(resp.status, StatusCode::OK);
}

#[test]
fn decode_codec() {
    let mut req_buf = BytesMut::from(
        &b"POST /upload HTTP/1.1\r\nHost: edge.velda.io\r\nExpect: 100-continue\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n6\r\npedia \r\n9\r\nin chunks\r\n0\r\nX-Trail: 1\r\n\r\n"[..],
    );
    let (head, framing) = decode_request_head(&mut req_buf, &TEST_CONFIG, None)
        .unwrap()
        .unwrap();
    assert!(head.is_expect_100_continue());
    assert_eq!(framing, Http1BodyFraming::Chunked);
    let body = decode_body(&mut req_buf, framing, &TEST_CONFIG)
        .unwrap()
        .unwrap();
    assert_eq!(body.as_slice(), b"Wikipedia in chunks");
    assert!(req_buf.is_empty());

    let partial =
        b"POST /stream HTTP/1.1\r\nHost: edge.velda.io\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nHello\r\n";
    let mut partial_buf = BytesMut::from(&partial[..]);
    assert!(
        decode_request(&mut partial_buf, &TEST_CONFIG)
            .unwrap()
            .is_none()
    );
    assert_eq!(partial_buf.len(), partial.len());

    let mut resp_buf = BytesMut::from(
        &b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </a.css>\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nHello\r\n6\r\n World\r\n0\r\n\r\n"[..],
    );
    let resp = decode_response(&mut resp_buf, &TEST_CONFIG)
        .unwrap()
        .unwrap();
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(resp.body.as_slice(), b"Hello World");
    assert!(resp_buf.is_empty());
}

#[test]
fn decode_rejects_invalid() {
    let mut cl_te = BytesMut::from(
        &b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"[..],
    );
    assert!(matches!(
        decode_request(&mut cl_te, &TEST_CONFIG),
        Err(Http1Outcome::SmugglingDetected(_))
    ));

    let mut dup_cl = BytesMut::from(
        &b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\nContent-Length: 10\r\n\r\n12345"[..],
    );
    assert!(matches!(
        decode_request(&mut dup_cl, &TEST_CONFIG),
        Err(Http1Outcome::SmugglingDetected(_))
    ));

    let mut no_host = BytesMut::from(&b"GET / HTTP/1.1\r\nUser-Agent: x\r\n\r\n"[..]);
    assert!(decode_request(&mut no_host, &TEST_CONFIG).is_err());

    let mut dup_host = BytesMut::from(&b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n"[..]);
    assert!(matches!(
        decode_request(&mut dup_host, &TEST_CONFIG),
        Err(Http1Outcome::SmugglingDetected(_))
    ));

    let mut huge_hdr = Vec::from(&b"GET / HTTP/1.1\r\nHost: a\r\nX-Spam: "[..]);
    huge_hdr.resize(70 * 1024, b'a');
    assert!(matches!(
        decode_request(&mut BytesMut::from(&huge_hdr[..]), &TEST_CONFIG),
        Err(Http1Outcome::HeaderTooLarge(_))
    ));

    let limits = Http1Config {
        max_body_size: 1024,
        ..TEST_CONFIG
    };
    let mut big_body =
        BytesMut::from(&b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 2048\r\n\r\n"[..]);
    assert!(matches!(
        decode_request(&mut big_body, &limits),
        Err(Http1Outcome::PayloadTooLarge(2048))
    ));

    assert!(parse_chunked_body(b"1 0\r\n1234567890123456\r\n0\r\n\r\n", 1024).is_err());
}

#[tokio::test]
async fn http10_keepalive() {
    let (mut c1, s1) = duplex(1024);
    let mut conn1 = Http1ServerConnection::new(s1, TEST_CONFIG);
    c1.write_all(b"GET /legacy HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let req1 = conn1.next_request().await.unwrap().unwrap();
    assert_eq!(req1.version, Version::HTTP_10);
    assert!(conn1.close_requested);

    let (mut c2, s2) = duplex(1024);
    let mut conn2 = Http1ServerConnection::new(s2, TEST_CONFIG);
    c2.write_all(b"GET /legacy HTTP/1.0\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n")
        .await
        .unwrap();
    let req2 = conn2.next_request().await.unwrap().unwrap();
    assert_eq!(req2.version, Version::HTTP_10);
    assert!(!conn2.close_requested);

    let resp = Http1ServerResponse::new(
        StatusCode::OK,
        Version::HTTP_10,
        HeaderWorkspace::empty(0),
        Body::Bytes(bytes::Bytes::from_static(b"OK")),
    );
    let mut dst = BytesMut::new();
    encode_response(&resp, &mut dst);
    assert!(dst.starts_with(b"HTTP/1.0 200 OK\r\n"));
}

#[tokio::test]
async fn server_phased_roundtrip() {
    let (mut client, server) = duplex(1024);
    let mut conn = Http1ServerConnection::new(server, TEST_CONFIG);

    tokio::spawn(async move {
        client
            .write_all(
                b"POST /api/v1/data HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nHELLO",
            )
            .await
            .unwrap();
        let mut resp_buf = [0u8; 1024];
        let n = client.read(&mut resp_buf).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(resp_str.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(resp_str.contains("WORLD"));
    });

    let (head, framing) = conn.next_request_head(None).await.unwrap().unwrap();
    assert_eq!(head.method, Method::POST);
    assert_eq!(head.uri.path(), "/api/v1/data");
    assert_eq!(framing, Http1BodyFraming::ContentLength(5));

    let body = conn.read_body(framing).await.unwrap();
    assert_eq!(body.as_slice(), b"HELLO");

    let resp_head =
        Http1ServerResponseHead::new(StatusCode::OK, Version::HTTP_11, HeaderWorkspace::empty(0));
    conn.send_parts(
        &resp_head,
        &Body::Bytes(bytes::Bytes::from_static(b"WORLD")),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn stream_chunked() {
    let (mut client, server) = duplex(4096);
    let mut conn = Http1ServerConnection::new(server, TEST_CONFIG);

    tokio::spawn(async move {
        let (head, framing) = conn.next_request_head(None).await.unwrap().unwrap();
        assert_eq!(head.method, Method::POST);
        assert_eq!(framing, Http1BodyFraming::Chunked);
        assert_eq!(
            conn.read_next_chunk().await.unwrap().as_deref(),
            Some(&b"hello"[..])
        );
        assert_eq!(
            conn.read_next_chunk().await.unwrap().as_deref(),
            Some(&b"world!"[..])
        );
        assert!(conn.read_next_chunk().await.unwrap().is_none());

        let resp_head = Http1ServerResponseHead::new(
            StatusCode::OK,
            Version::HTTP_11,
            HeaderWorkspace::empty(0),
        );
        conn.send_chunked_head(&resp_head).await.unwrap();
        send_chunk(&mut conn.stream, b"first").await.unwrap();
        send_coalesced_chunks(
            &mut conn.stream,
            &[
                bytes::Bytes::from_static(b"sec"),
                bytes::Bytes::from_static(b"ond"),
            ],
        )
        .await
        .unwrap();
        send_chunked_end(&mut conn.stream).await.unwrap();
    });

    client
        .write_all(
            b"POST /events HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\nworld!\r\n0\r\n\r\n",
        )
        .await
        .unwrap();

    let mut read_buf = BytesMut::with_capacity(4096);
    let (head, framing) = loop {
        if let Some(parts) = decode_response_head(&mut read_buf, &TEST_CONFIG).unwrap() {
            break parts;
        }
        assert!(client.read_buf(&mut read_buf).await.unwrap() > 0);
    };
    assert_eq!(head.status, StatusCode::OK);
    assert_eq!(framing, Http1BodyFraming::Chunked);

    let mut received = Vec::new();
    loop {
        if let Some((wire_len, payload, is_term)) = parse_single_chunk(&read_buf).unwrap() {
            received.extend_from_slice(payload);
            read_buf.advance(wire_len);
            if is_term {
                break;
            }
            continue;
        }
        assert!(client.read_buf(&mut read_buf).await.unwrap() > 0);
    }
    assert_eq!(received, b"firstsecond");
}

#[tokio::test]
async fn read_body_slab() {
    use velda_core::memory::{ArenaConfig, MemoryArena};

    let (mut client, server) = duplex(4096);
    let mut conn = Http1ServerConnection::new(server, TEST_CONFIG);
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 2 * 1024 * 1024,
        num_lanes: 1,
        ready_low_watermark_pages: 4,
        commit_stride_pages: 4,
    });
    let payload = b"slab payload verification";

    tokio::spawn(async move {
        let req = format!(
            "POST /submit HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        client.write_all(req.as_bytes()).await.unwrap();
        client.write_all(payload).await.unwrap();
    });

    let owner = arena.register_owner("test_h1_io");
    let (_head, framing) = conn.next_request_head(None).await.unwrap().unwrap();
    assert_eq!(arena.owner_pages(owner), 0);

    let body = conn
        .read_body_into_slab(framing, Some((&arena, owner)))
        .await
        .unwrap();
    assert!(matches!(body, Body::Region(_)));
    assert_eq!(body.as_slice(), payload);
    assert_eq!(arena.owner_pages(owner), 1);

    drop(body);
    assert_eq!(arena.owner_pages(owner), 0);
}
