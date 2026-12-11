use bytes::Bytes;
use http::{Method, StatusCode};
use tokio::io::duplex;
use tokio::net::TcpListener;
use velda_core::Body;
use velda_core::memory::header::HeaderWorkspace;
use velda_http2::client::connector;
use velda_http2::config::Http2Config;
use velda_http2::outcome::Http2Outcome;
use velda_http2::server::connection::Http2ServerConnection;

const TEST_CONFIG: Http2Config = Http2Config::from_hardware(4, 8 * 1024 * 1024 * 1024);

#[tokio::test]
async fn server_client_roundtrip() {
    let (client_io, server_io) = duplex(64 * 1024);

    let client_task = tokio::spawn(async move {
        let (mut client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let req = http::Request::post("https://example.com/echo")
            .body(())
            .unwrap();
        let (resp_fut, mut send_stream) = client.send_request(req, false).unwrap();
        send_stream
            .send_data(Bytes::from_static(b"hello h2"), true)
            .unwrap();
        let (parts, mut body) = resp_fut.await.unwrap().into_parts();
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(&body.data().await.unwrap().unwrap()[..], b"hello h2 echo");

        let req_204 = http::Request::delete("https://example.com/item")
            .body(())
            .unwrap();
        let (resp_fut, _) = client.send_request(req_204, true).unwrap();
        let (parts, mut body) = resp_fut.await.unwrap().into_parts();
        assert_eq!(parts.status, StatusCode::NO_CONTENT);
        assert!(body.data().await.is_none());

        let req_head = http::Request::head("https://example.com/item")
            .body(())
            .unwrap();
        let (resp_fut, _) = client.send_request(req_head, true).unwrap();
        let (parts, mut body) = resp_fut.await.unwrap().into_parts();
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(parts.headers.get("content-length").unwrap(), "1024");
        assert!(body.data().await.is_none());
    });

    let mut server_conn = Http2ServerConnection::handshake(server_io, TEST_CONFIG)
        .await
        .unwrap();

    let (req, mut responder) = server_conn.accept_request().await.unwrap().unwrap();
    assert_eq!(req.method, Method::POST);
    assert_eq!(req.uri.path(), "/echo");
    assert_eq!(req.body.as_slice(), b"hello h2");
    responder
        .send_response(&velda_core::L7Response::from_bytes(
            StatusCode::OK,
            b"hello h2 echo".to_vec(),
        ))
        .unwrap();

    let (_req, mut responder) = server_conn.accept_request().await.unwrap().unwrap();
    responder
        .send_response(&velda_core::L7Response::from_bytes(
            StatusCode::NO_CONTENT,
            b"must-be-ignored".to_vec(),
        ))
        .unwrap();

    let (_req, mut responder) = server_conn.accept_request().await.unwrap().unwrap();
    let mut head_headers = HeaderWorkspace::empty(2);
    head_headers.insert("content-length", http::HeaderValue::from_static("1024"));
    responder
        .send_response(&velda_core::L7Response::new(
            StatusCode::OK,
            http::Version::HTTP_2,
            head_headers,
            Body::Empty,
        ))
        .unwrap();

    client_task.await.unwrap();
}

#[tokio::test]
async fn multiplex_streams() {
    let (client_io, server_io) = duplex(128 * 1024);

    tokio::spawn(async move {
        let (client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let mut join_set = tokio::task::JoinSet::new();
        for i in 0..4 {
            let mut client = client.clone();
            join_set.spawn(async move {
                let req = http::Request::get(format!("https://example.com/stream/{i}"))
                    .body(())
                    .unwrap();
                let (resp_fut, _) = client.send_request(req, true).unwrap();
                let (parts, mut body) = resp_fut.await.unwrap().into_parts();
                assert_eq!(parts.status, StatusCode::OK);
                assert_eq!(
                    &body.data().await.unwrap().unwrap()[..],
                    format!("response-{i}").as_bytes()
                );
            });
        }
        while let Some(res) = join_set.join_next().await {
            res.unwrap();
        }
    });

    let mut server_conn = Http2ServerConnection::handshake(server_io, TEST_CONFIG)
        .await
        .unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..4 {
        let (h2_req, mut responder) = server_conn.accept_h2_request().await.unwrap().unwrap();
        tasks.spawn(async move {
            let id = h2_req.head.uri.path().trim_start_matches("/stream/");
            responder
                .send_parts(
                    StatusCode::OK,
                    &HeaderWorkspace::empty(0),
                    &Body::Bytes(format!("response-{id}").into_bytes().into()),
                )
                .unwrap();
        });
    }
    while let Some(res) = tasks.join_next().await {
        res.unwrap();
    }
}

#[tokio::test]
async fn payload_limit() {
    let (client_io, server_io) = duplex(64 * 1024);

    tokio::spawn(async move {
        let (mut client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let req = http::Request::post("https://example.com/upload")
            .body(())
            .unwrap();
        let (resp_fut, mut send_stream) = client.send_request(req, false).unwrap();
        send_stream
            .send_data(Bytes::from(vec![b'A'; 100]), true)
            .unwrap();
        let _ = resp_fut.await;
    });

    let mut tight_config = TEST_CONFIG;
    tight_config.max_body_size = 50;
    let mut server_conn = Http2ServerConnection::handshake(server_io, tight_config)
        .await
        .unwrap();
    assert!(matches!(
        server_conn.accept_h2_request().await,
        Err(Http2Outcome::PayloadTooLarge(n)) if n > 50
    ));
}

#[tokio::test]
async fn upstream_connector() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        let mut server = h2::server::handshake(sock).await.unwrap();
        while let Some(res) = server.accept().await {
            let (req, mut respond) = res.unwrap();
            assert_eq!(req.method(), Method::GET);
            assert_eq!(req.uri().path(), "/health");
            let resp = http::Response::builder().status(200).body(()).unwrap();
            let mut send = respond.send_response(resp, false).unwrap();
            send.send_data(Bytes::from_static(b"h2 alive"), true)
                .unwrap();
        }
    });

    let (ip, port_be) = match backend_addr {
        std::net::SocketAddr::V4(v4) => (
            velda_core::lut::ip::v4_to_u128(v4.ip().to_bits()),
            v4.port().to_be(),
        ),
        std::net::SocketAddr::V6(v6) => (v6.ip().to_bits(), v6.port().to_be()),
    };
    let client = connector::connect(ip, port_be, None, &TEST_CONFIG, None, None)
        .await
        .unwrap();
    let (resp_fut, _) = client
        .send_request(
            Method::GET,
            "http://localhost/health".parse().unwrap(),
            HeaderWorkspace::empty(0),
            true,
        )
        .await
        .unwrap();
    let mut resp = resp_fut.await.unwrap();
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(
        resp.body.recv_chunk().await.unwrap().as_deref(),
        Some(&b"h2 alive"[..])
    );
}

#[tokio::test]
async fn streaming_and_trailers() {
    let (client_io, server_io) = duplex(64 * 1024);

    let client_task = tokio::spawn(async move {
        let (mut client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let req = http::Request::post("https://example.com/duplex")
            .body(())
            .unwrap();
        let (resp_fut, mut send_stream) = client.send_request(req, false).unwrap();
        send_stream
            .send_data(Bytes::from_static(b"part-1;"), false)
            .unwrap();
        send_stream
            .send_data(Bytes::from_static(b"part-2;"), true)
            .unwrap();

        let (parts, mut body) = resp_fut.await.unwrap().into_parts();
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(parts.headers.get("x-custom-stream").unwrap(), "active");
        assert_eq!(&body.data().await.unwrap().unwrap()[..], b"chunk-1;");
        assert_eq!(&body.data().await.unwrap().unwrap()[..], b"chunk-2;");

        let trailers = body.trailers().await.unwrap().unwrap();
        assert_eq!(trailers.get("grpc-status").unwrap(), "0");
        assert!(trailers.get("connection").is_none());
    });

    let mut server_conn = Http2ServerConnection::handshake(server_io, TEST_CONFIG)
        .await
        .unwrap();
    let (_head, mut receiver, mut responder) = server_conn
        .accept_streaming_request()
        .await
        .unwrap()
        .unwrap();

    let mut uploaded = Vec::new();
    while let Some(chunk) = receiver.recv_chunk().await.unwrap() {
        uploaded.extend_from_slice(&chunk);
    }
    assert_eq!(uploaded, b"part-1;part-2;");

    let mut headers = HeaderWorkspace::empty(2);
    headers.insert("x-custom-stream", "active".parse().unwrap());
    headers.insert("connection", "keep-alive".parse().unwrap());
    let mut sender = responder
        .send_stream_response(StatusCode::OK, &headers)
        .unwrap();
    sender
        .send_chunk(Bytes::from_static(b"chunk-1;"))
        .await
        .unwrap();
    sender
        .send_chunk(Bytes::from_static(b"chunk-2;"))
        .await
        .unwrap();

    let mut trailers = HeaderWorkspace::empty(4);
    trailers.insert("grpc-status", "0".parse().unwrap());
    trailers.insert("connection", "close".parse().unwrap());
    sender.send_trailers(trailers).unwrap();

    client_task.await.unwrap();
}

#[tokio::test]
async fn consume_all_slab() {
    use velda_core::memory::{ArenaConfig, MemoryArena};

    let (client_io, server_io) = duplex(64 * 1024);
    let arena = MemoryArena::new(ArenaConfig {
        max_bytes: 2 * 1024 * 1024,
        num_lanes: 1,
        ready_low_watermark_pages: 4,
        commit_stride_pages: 4,
    });
    let payload = b"HTTP/2 multi-chunk payload into pre-warmed arena page verification.";

    tokio::spawn(async move {
        let (mut client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let req = http::Request::post("https://example.com/slab-upload")
            .body(())
            .unwrap();
        let (resp_fut, mut send_stream) = client.send_request(req, false).unwrap();
        send_stream
            .send_data(Bytes::copy_from_slice(&payload[..30]), false)
            .unwrap();
        send_stream
            .send_data(Bytes::copy_from_slice(&payload[30..]), true)
            .unwrap();
        let _ = resp_fut.await;
    });

    let mut server_conn = Http2ServerConnection::handshake(server_io, TEST_CONFIG)
        .await
        .unwrap();
    let (_head, mut receiver, _responder) = server_conn
        .accept_streaming_request()
        .await
        .unwrap()
        .unwrap();

    let owner = arena.register_owner("test_h2_io");
    assert_eq!(arena.owner_pages(owner), 0);
    let body = receiver
        .consume_all_into_slab(Some((&arena, owner)))
        .await
        .unwrap();
    assert!(matches!(body, Body::Region(_)));
    assert_eq!(body.as_slice(), payload);
    assert_eq!(arena.owner_pages(owner), 1);

    drop(body);
    assert_eq!(arena.owner_pages(owner), 0);
}

#[tokio::test]
async fn stateless_early_error() {
    let (client_io, server_io) = duplex(64 * 1024);

    let client_handle = tokio::spawn(async move {
        let (mut client, h2_conn) = h2::client::handshake(client_io).await.unwrap();
        tokio::spawn(async move {
            let _ = h2_conn.await;
        });

        let req_early = http::Request::post("https://example.com/shed")
            .body(())
            .unwrap();
        let (resp1_fut, mut upload1) = client.send_request(req_early, false).unwrap();
        upload1
            .send_data(Bytes::from_static(b"partial-body"), false)
            .unwrap();

        let (parts1, mut body1) = resp1_fut.await.unwrap().into_parts();
        assert_eq!(parts1.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(parts1.headers.get("retry-after").unwrap(), "1");
        assert_eq!(parts1.headers.get("x-request-id").unwrap(), "rid-429");
        assert_eq!(parts1.headers.get("alt-svc").unwrap(), "h3=\":443\"; ma=60");
        assert!(body1.data().await.is_none());

        let req_ok = http::Request::get("https://example.com/ok")
            .body(())
            .unwrap();
        let (resp2_fut, _) = client.send_request(req_ok, true).unwrap();
        let (parts2, mut body2) = resp2_fut.await.unwrap().into_parts();
        assert_eq!(parts2.status, StatusCode::OK);
        assert_eq!(parts2.headers.get("x-custom-ok").unwrap(), "velda-ok");
        assert_eq!(
            &body2.data().await.unwrap().unwrap()[..],
            b"hello-after-early"
        );
    });

    let mut server_conn = Http2ServerConnection::handshake(server_io, TEST_CONFIG)
        .await
        .unwrap();

    let (_head1, _rx1, mut responder1) = server_conn
        .accept_streaming_request()
        .await
        .unwrap()
        .unwrap();
    responder1.request_id = Some(http::HeaderValue::from_static("rid-429"));
    let alt_svc = http::HeaderValue::from_static("h3=\":443\"; ma=60");
    responder1
        .send_early_error(StatusCode::TOO_MANY_REQUESTS, Some(&alt_svc), true)
        .unwrap();

    let (_head2, mut responder2) = server_conn.accept_request().await.unwrap().unwrap();
    let mut ok_resp =
        velda_core::L7Response::from_bytes(StatusCode::OK, b"hello-after-early".as_slice());
    ok_resp
        .headers
        .insert("x-custom-ok", http::HeaderValue::from_static("velda-ok"));
    responder2.send_response(&ok_resp).unwrap();

    client_handle.await.unwrap();
}
