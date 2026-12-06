mod common;

use common::make_test_cert;
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
use velda_tls::client::TlsClientEngine;
use velda_tls::{ClientTlsConfig, ServerTlsConfig, TlsEngine, TlsError, TlsServerEngine};

#[tokio::test]
async fn engine_end_to_end() {
    let (server_cert, server_key) = make_test_cert(vec!["gateway.example.com".into()]);
    let (backend_cert, backend_key) = make_test_cert(vec!["backend.internal".into()]);

    let servers = vec![ServerTlsConfig {
        sni: vec!["gateway.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into(), "http/1.1".into()],
        cert_pem: server_cert,
        key_pem: server_key,
        client_ca_pem: None,
    }];

    let upstreams = vec![ClientTlsConfig {
        sni: vec!["backend.internal".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        ca_pem: Some(backend_cert.clone()),
        client_cert_pem: None,
        client_key_pem: None,
        insecure_skip_verify: false,
    }];

    let engine = TlsEngine::new(&servers, &upstreams).unwrap();

    assert_eq!(engine.client().len(), 1);
    assert!(!engine.client().is_empty());
    assert!(engine.client().contains_sni("backend.internal"));
    assert!(!engine.client().contains_sni("unknown.internal"));
    assert!(engine.client().get_connector("backend.internal").is_some());
    assert!(engine.client().get_connector("missing.internal").is_none());

    let backend_server_engine = TlsServerEngine::new(&[ServerTlsConfig {
        sni: vec!["backend.internal".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: backend_cert,
        key_pem: backend_key,
        client_ca_pem: None,
    }])
    .unwrap();

    let (edge_io, backend_io) = duplex(65536);

    let backend_task = tokio::spawn(async move {
        let mut stream = backend_server_engine
            .accept(backend_io)
            .await
            .unwrap()
            .stream;
        let mut buf = [0u8; 4];
        stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"req1");
        stream.write_all(b"res1").await.unwrap();
    });

    let mut edge_upstream_stream = engine.connect("backend.internal", edge_io).await.unwrap();
    edge_upstream_stream.write_all(b"req1").await.unwrap();
    let mut reply = [0u8; 4];
    edge_upstream_stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"res1");

    backend_task.await.unwrap();
}

#[tokio::test]
async fn stateless_accept_connect() {
    let (server_cert, server_key) = make_test_cert(vec!["direct.example.com".into()]);

    let server_cfg = ServerTlsConfig {
        sni: vec!["direct.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: server_cert.clone(),
        key_pem: server_key,
        client_ca_pem: None,
    };
    let arc_server_config = ServerTlsConfig::build(&[server_cfg]).unwrap();

    let client_cfg = ClientTlsConfig {
        sni: vec!["direct.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        ca_pem: Some(server_cert),
        client_cert_pem: None,
        client_key_pem: None,
        insecure_skip_verify: false,
    };
    let arc_client_config = client_cfg.build().unwrap();

    let (client_io, server_io) = duplex(65536);

    let server_task = tokio::spawn(async move {
        let mut server_stream = TlsServerEngine::from_config(arc_server_config)
            .accept(server_io)
            .await
            .unwrap()
            .stream;
        let mut buf = [0u8; 4];
        server_stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        server_stream.write_all(b"pong").await.unwrap();
    });

    let mut client_stream =
        velda_tls::client::connect(client_io, &arc_client_config, "direct.example.com")
            .await
            .unwrap();
    client_stream.write_all(b"ping").await.unwrap();
    let mut reply = [0u8; 4];
    client_stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"pong");

    server_task.await.unwrap();
}

#[tokio::test]
async fn engine_negative_paths() {
    let client_engine = TlsClientEngine::new(&[]).unwrap();
    assert!(client_engine.is_empty());
    assert_eq!(client_engine.len(), 0);

    let (io1, _io2) = duplex(1024);
    assert!(matches!(
        client_engine.connect("unknown.backend.internal", io1).await,
        Err(TlsError::UpstreamTargetNotFound(_))
    ));

    let (io3, _io4) = duplex(1024);
    assert!(matches!(
        client_engine.connect("!@#$%^ invalid dns", io3).await,
        Err(TlsError::UpstreamTargetNotFound(_) | TlsError::SniNotFound(_))
    ));

    let engine = TlsEngine::new(&[], &[]).unwrap();
    assert!(engine.server().is_none());
    let (io5, _io6) = duplex(1024);
    let err = engine.accept(io5).await.unwrap_err();
    assert!(matches!(err, TlsError::HandshakeFailed(_)));
    assert!(
        err.to_string()
            .contains("No downstream TLS servers configured")
    );
}

#[test]
fn config_validation() {
    let (cert_pem, key_pem) = make_test_cert(vec!["test.internal".into()]);

    let cfg_no_key = ClientTlsConfig {
        sni: vec!["test.internal".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        client_cert_pem: Some(cert_pem),
        ..Default::default()
    };
    assert!(matches!(
        cfg_no_key.build().unwrap_err(),
        TlsError::InvalidPrivateKey(_)
    ));

    let cfg_no_cert = ClientTlsConfig {
        sni: vec!["test.internal".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        client_key_pem: Some(key_pem),
        ..Default::default()
    };
    assert!(matches!(
        cfg_no_cert.build().unwrap_err(),
        TlsError::InvalidCertificate(_)
    ));

    let bad_sni = ClientTlsConfig {
        sni: vec!["!@# invalid dns name".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        ..Default::default()
    };
    assert!(matches!(
        TlsClientEngine::new(&[bad_sni]),
        Err(TlsError::SniNotFound(_))
    ));
}

#[tokio::test]
async fn insecure_skip_verify() {
    let (server_cert, server_key) = make_test_cert(vec!["self-signed.internal".into()]);

    let server_cfg = ServerTlsConfig {
        sni: vec!["self-signed.internal".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: server_cert,
        key_pem: server_key,
        client_ca_pem: None,
    };
    let server_engine = TlsServerEngine::new(&[server_cfg]).unwrap();

    {
        let secure_cfg = ClientTlsConfig {
            sni: vec!["self-signed.internal".into()],
            versions: vec!["tls1.3".into()],
            alpn: vec!["h2".into()],
            insecure_skip_verify: false,
            ..Default::default()
        };
        let client_engine = TlsClientEngine::new(&[secure_cfg]).unwrap();
        let (client_io, server_io) = duplex(65536);

        let s_engine = server_engine.clone();
        let server_task = tokio::spawn(async move { s_engine.accept(server_io).await });
        let client_res = client_engine
            .connect("self-signed.internal", client_io)
            .await;
        let _ = server_task.await;
        assert!(client_res.is_err());
    }

    {
        let insecure_cfg = ClientTlsConfig {
            sni: vec!["self-signed.internal".into()],
            versions: vec!["tls1.3".into()],
            alpn: vec!["h2".into()],
            insecure_skip_verify: true,
            ..Default::default()
        };
        let client_engine = TlsClientEngine::new(&[insecure_cfg]).unwrap();
        let (client_io, server_io) = duplex(65536);

        let s_engine = server_engine.clone();
        let server_task = tokio::spawn(async move { s_engine.accept(server_io).await });
        let client_res = client_engine
            .connect("self-signed.internal", client_io)
            .await;
        let server_res = server_task.await.unwrap();
        assert!(client_res.is_ok());
        assert!(server_res.is_ok());
    }
}
