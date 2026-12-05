use std::net::SocketAddr;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use http::{HeaderValue, Method, StatusCode, Uri};
use tokio::net::TcpListener;
use velda_core::{Body, HeaderWorkspace, L7Request};
use velda_grpc::GrpcStatus;
use velda_grpc::config::GrpcConfig;
use velda_grpc::frame::{decode_grpc_frame, encode_grpc_frame};
use velda_grpc::tcp::client::connector::GrpcUpstreamConnector;
use velda_grpc::tcp::server::connection::GrpcServerConnection;

async fn connect_client(addr: SocketAddr, config: &GrpcConfig) -> GrpcUpstreamConnector {
    tokio::time::sleep(Duration::from_millis(10)).await;
    let ip = match addr {
        SocketAddr::V4(v4) => velda_core::lut::ip::v4_to_u128(v4.ip().to_bits()),
        SocketAddr::V6(v6) => v6.ip().to_bits(),
    };
    GrpcUpstreamConnector::connect(ip, addr.port().to_be(), None, config, None, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn unary_and_trailers() {
    let config = GrpcConfig::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut conn = GrpcServerConnection::handshake(socket, &config)
            .await
            .unwrap();

        while let Some(mut stream) = conn.accept().await.unwrap() {
            match stream.head.uri.path() {
                "/test.UnaryService/EchoUnary" => {
                    let msg = stream.read_unary_message(10 * 1024 * 1024).await.unwrap();
                    assert_eq!(msg, Some(Bytes::from_static(b"hello_unary")));
                    stream
                        .respond
                        .send_unary_response(GrpcStatus::Ok, Some(b"world_unary"), None)
                        .await
                        .unwrap();
                }
                _ => {
                    stream
                        .respond
                        .send_trailers_only(GrpcStatus::NotFound, Some("custom entity not found"))
                        .unwrap();
                }
            }
        }
    });

    let mut connector = connect_client(server_addr, &config).await;

    let mut req_body = BytesMut::new();
    encode_grpc_frame(b"hello_unary", false, &mut req_body);
    let mut headers = HeaderWorkspace::empty(4);
    headers.insert("content-type", HeaderValue::from_static("application/grpc"));
    headers.insert("te", HeaderValue::from_static("trailers"));

    let req = L7Request::new(
        Method::POST,
        Uri::from_static("http://localhost/test.UnaryService/EchoUnary"),
        http::Version::HTTP_2,
        headers.clone(),
        Body::Bytes(req_body.freeze()),
    );
    let resp = connector.invoke_unary(&req, &config).await.unwrap();
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(resp.headers.get("grpc-status").unwrap(), "0");
    let Body::Bytes(body_bytes) = resp.body else {
        panic!("Expected binary body");
    };
    let mut buf = BytesMut::from(&body_bytes[..]);
    let (compressed, payload) = decode_grpc_frame(&mut buf).unwrap().unwrap();
    assert!(!compressed);
    assert_eq!(&payload[..], b"world_unary");

    let missing_req = L7Request::new(
        Method::POST,
        Uri::from_static("http://localhost/test.UnaryService/MissingEntity"),
        http::Version::HTTP_2,
        headers,
        Body::Empty,
    );
    let err_resp = connector.invoke_unary(&missing_req, &config).await.unwrap();
    assert_eq!(err_resp.status, StatusCode::OK);
    assert_eq!(err_resp.headers.get("grpc-status").unwrap(), "5");
    assert_eq!(
        err_resp.headers.get("grpc-message").unwrap(),
        "custom entity not found"
    );

    server_task.abort();
}

#[tokio::test]
async fn streaming_roundtrip() {
    let config = GrpcConfig::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut conn = GrpcServerConnection::handshake(socket, &config)
            .await
            .unwrap();

        while let Some(mut stream) = conn.accept().await.unwrap() {
            tokio::spawn(async move {
                let mut resp_ws = HeaderWorkspace::empty(2);
                resp_ws.insert("content-type", HeaderValue::from_static("application/grpc"));
                let mut send = stream
                    .respond
                    .send_response_headers(StatusCode::OK, &resp_ws, false)
                    .unwrap()
                    .unwrap();

                while let Some(chunk) = stream.receiver.recv_chunk().await.unwrap() {
                    let mut b = BytesMut::from(&chunk[..]);
                    let (_, payload) = decode_grpc_frame(&mut b).unwrap().unwrap();
                    let mut echo_frame = BytesMut::new();
                    let mut echo_data = b"echo:".to_vec();
                    echo_data.extend_from_slice(&payload);
                    encode_grpc_frame(&echo_data, false, &mut echo_frame);
                    send.send_chunk(echo_frame.freeze()).await.unwrap();
                }

                let mut trailers = HeaderWorkspace::empty(2);
                trailers.insert("grpc-status", HeaderValue::from_static("0"));
                send.send_trailers(trailers).unwrap();
            });
        }
    });

    let connector = connect_client(server_addr, &config).await;

    let mut req_ws = HeaderWorkspace::empty(2);
    req_ws.insert("content-type", HeaderValue::from_static("application/grpc"));

    let (resp_fut, mut send_stream) = connector
        .open_stream(
            Method::POST,
            Uri::from_static("http://localhost/test.Bidi/Chat"),
            req_ws,
            false,
        )
        .await
        .unwrap();

    let mut f1 = BytesMut::new();
    encode_grpc_frame(b"ping_1", false, &mut f1);
    send_stream.send_chunk(f1.freeze(), false).await.unwrap();

    let mut resp = resp_fut.await.unwrap();
    assert_eq!(resp.status, StatusCode::OK);

    let r1 = resp.body.recv_chunk().await.unwrap().unwrap();
    let mut b1 = BytesMut::from(&r1[..]);
    assert_eq!(
        &decode_grpc_frame(&mut b1).unwrap().unwrap().1[..],
        b"echo:ping_1"
    );

    let mut f2 = BytesMut::new();
    encode_grpc_frame(b"ping_2", false, &mut f2);
    send_stream.send_chunk(f2.freeze(), true).await.unwrap();

    let r2 = resp.body.recv_chunk().await.unwrap().unwrap();
    let mut b2 = BytesMut::from(&r2[..]);
    assert_eq!(
        &decode_grpc_frame(&mut b2).unwrap().unwrap().1[..],
        b"echo:ping_2"
    );

    let trailers = resp.body.trailers().await.unwrap().unwrap();
    assert_eq!(trailers.get("grpc-status").unwrap(), "0");

    server_task.abort();
}

#[tokio::test]
async fn payload_limit() {
    let restricted_config = GrpcConfig {
        max_message_size: 32,
        ..Default::default()
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut conn = GrpcServerConnection::handshake(socket, &restricted_config)
            .await
            .unwrap();

        while let Some(mut stream) = conn.accept().await.unwrap() {
            match stream
                .read_raw_message(restricted_config.max_message_size)
                .await
            {
                Ok(_) => {
                    stream
                        .respond
                        .send_unary_response(GrpcStatus::Ok, Some(b"ok"), None)
                        .await
                        .unwrap();
                }
                Err(_) => {
                    stream
                        .respond
                        .send_trailers_only(
                            GrpcStatus::ResourceExhausted,
                            Some("request message size exceeds limit"),
                        )
                        .unwrap();
                }
            }
        }
    });

    let mut connector = connect_client(server_addr, &restricted_config).await;

    let mut req_body = BytesMut::new();
    encode_grpc_frame(&[42u8; 100], false, &mut req_body);

    let mut headers = HeaderWorkspace::empty(2);
    headers.insert("content-type", HeaderValue::from_static("application/grpc"));

    let req = L7Request::new(
        Method::POST,
        Uri::from_static("http://localhost/test.Unary/TooLarge"),
        http::Version::HTTP_2,
        headers,
        Body::Bytes(req_body.freeze()),
    );

    let client_config = GrpcConfig::default();
    let resp = connector.invoke_unary(&req, &client_config).await.unwrap();
    assert_eq!(resp.status, StatusCode::OK);
    assert_eq!(resp.headers.get("grpc-status").unwrap(), "8");
    assert_eq!(
        resp.headers.get("grpc-message").unwrap(),
        "request message size exceeds limit"
    );

    server_task.abort();
}
