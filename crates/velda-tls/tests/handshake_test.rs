mod common;

use common::{make_client_connector, make_test_cert};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
use velda_tls::{ServerTlsConfig, TlsServerEngine};

#[tokio::test]
async fn handshake_and_alpn() {
    let (cert_pem, key_pem) =
        make_test_cert(vec!["api.example.com".into(), "*.service.local".into()]);

    let server_config = ServerTlsConfig {
        sni: vec!["api.example.com".into(), "*.service.local".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into(), "http/1.1".into()],
        cert_pem: cert_pem.clone(),
        key_pem,
        client_ca_pem: None,
    };

    let server_engine = TlsServerEngine::new(&[server_config]).unwrap();
    let connector = make_client_connector(&cert_pem, Some(vec!["h2"]));

    let (client_io, server_io) = duplex(65536);

    let server_task = {
        let server_engine = server_engine.clone();
        tokio::spawn(async move {
            let mut tls_stream = server_engine.accept(server_io).await.unwrap().stream;
            let info = TlsServerEngine::extract_handshake_info(&tls_stream);
            assert_eq!(info.alpn.as_deref(), Some("h2"));
            assert_eq!(info.sni.as_deref(), Some("api.example.com"));

            let mut buf = [0u8; 5];
            tls_stream.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping!");

            tls_stream.write_all(b"pong!").await.unwrap();
            tls_stream.flush().await.unwrap();
        })
    };

    let server_name = ServerName::try_from("api.example.com".to_string()).unwrap();
    let mut client_stream = connector.connect(server_name, client_io).await.unwrap();

    client_stream.write_all(b"ping!").await.unwrap();
    client_stream.flush().await.unwrap();

    let mut response = [0u8; 5];
    client_stream.read_exact(&mut response).await.unwrap();
    assert_eq!(&response, b"pong!");

    server_task.await.unwrap();
}

#[tokio::test]
async fn reject_unknown_sni() {
    let (cert_pem, key_pem) = make_test_cert(vec!["api.example.com".into()]);

    let server_config = ServerTlsConfig {
        sni: vec!["api.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: cert_pem.clone(),
        key_pem,
        client_ca_pem: None,
    };

    let server_engine = TlsServerEngine::new(&[server_config]).unwrap();
    let connector = make_client_connector(&cert_pem, Some(vec!["h2"]));

    let (client_io, server_io) = duplex(65536);

    let server_task = {
        let server_engine = server_engine.clone();
        tokio::spawn(async move {
            assert!(server_engine.accept(server_io).await.is_err());
        })
    };

    let server_name = ServerName::try_from("unknown.domain.com".to_string()).unwrap();
    assert!(connector.connect(server_name, client_io).await.is_err());
    server_task.await.unwrap();
}

#[tokio::test]
async fn handshake_timeout() {
    let (cert_pem, key_pem) = make_test_cert(vec!["timeout.test".into()]);

    let server_config = ServerTlsConfig {
        sni: vec!["timeout.test".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: cert_pem.clone(),
        key_pem,
        client_ca_pem: None,
    };

    let server_engine = TlsServerEngine::new(&[server_config]).unwrap();

    {
        let (_client_io, server_io) = duplex(1024);
        let err = server_engine
            .accept_with_timeout(server_io, std::time::Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("timed out"));
    }

    {
        let (client_io, server_io) = duplex(65536);
        let s_engine = server_engine.clone();

        let srv_task = tokio::spawn(async move {
            assert!(
                s_engine
                    .accept_with_timeout(server_io, std::time::Duration::from_millis(500))
                    .await
                    .is_ok()
            );
        });

        let connector = make_client_connector(&cert_pem, Some(vec!["h2"]));
        let s_name = ServerName::try_from("timeout.test".to_string()).unwrap();
        let client_res = connector.connect(s_name, client_io).await;
        assert!(client_res.is_ok());
        srv_task.await.unwrap();
    }
}

#[tokio::test]
async fn version_enforcement() {
    let (cert_pem, key_pem) = make_test_cert(vec!["version.test".into()]);

    let server_engine_tls13 = TlsServerEngine::new(&[ServerTlsConfig {
        sni: vec!["version.test".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: cert_pem.clone(),
        key_pem: key_pem.clone(),
        client_ca_pem: None,
    }])
    .unwrap();

    let client_engine_13 = velda_tls::TlsClientEngine::new(&[velda_tls::ClientTlsConfig {
        sni: vec!["version.test".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        ca_pem: Some(cert_pem.clone()),
        ..Default::default()
    }])
    .unwrap();

    let (client_io, server_io) = duplex(65536);
    let s_engine = server_engine_tls13.clone();
    let srv_task = tokio::spawn(async move { s_engine.accept(server_io).await });
    let client_res = client_engine_13.connect("version.test", client_io).await;
    assert!(client_res.is_ok());
    assert!(srv_task.await.unwrap().is_ok());

    let client_engine_12 = velda_tls::TlsClientEngine::new(&[velda_tls::ClientTlsConfig {
        sni: vec!["version.test".into()],
        versions: vec!["tls1.2".into()],
        alpn: vec!["h2".into()],
        ca_pem: Some(cert_pem.clone()),
        ..Default::default()
    }])
    .unwrap();

    let (client_io2, server_io2) = duplex(65536);
    let s_engine2 = server_engine_tls13.clone();
    let srv_task2 = tokio::spawn(async move { s_engine2.accept(server_io2).await });
    assert!(
        client_engine_12
            .connect("version.test", client_io2)
            .await
            .is_err()
    );
    let _ = srv_task2.await;

    let server_engine_tls12 = TlsServerEngine::new(&[ServerTlsConfig {
        sni: vec!["version.test".into()],
        versions: vec!["tls1.2".into()],
        alpn: vec!["http/1.1".into()],
        cert_pem,
        key_pem,
        client_ca_pem: None,
    }])
    .unwrap();

    let (client_io3, server_io3) = duplex(65536);
    let s_engine3 = server_engine_tls12.clone();
    let srv_task3 = tokio::spawn(async move { s_engine3.accept(server_io3).await });
    assert!(
        client_engine_13
            .connect("version.test", client_io3)
            .await
            .is_err()
    );
    let _ = srv_task3.await;
}

#[tokio::test]
async fn multi_domain_alpn_isolation() {
    let (cert_pem_h2, key_pem_h2) = make_test_cert(vec!["api.example.com".into()]);
    let server_config_h2 = ServerTlsConfig {
        sni: vec!["api.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem: cert_pem_h2.clone(),
        key_pem: key_pem_h2,
        client_ca_pem: None,
    };

    let (cert_pem_h1, key_pem_h1) = make_test_cert(vec!["legacy.example.com".into()]);
    let server_config_h1 = ServerTlsConfig {
        sni: vec!["legacy.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["http/1.1".into()],
        cert_pem: cert_pem_h1.clone(),
        key_pem: key_pem_h1,
        client_ca_pem: None,
    };

    let server_engine = TlsServerEngine::new(&[server_config_h2, server_config_h1]).unwrap();
    assert!(server_engine.sni_configs().is_some());

    let client_connector_h2 = make_client_connector(&cert_pem_h2, Some(vec!["h2", "http/1.1"]));
    let client_connector_h1 = make_client_connector(&cert_pem_h1, Some(vec!["h2", "http/1.1"]));

    {
        let (client_io, server_io) = duplex(65536);
        let s_engine = server_engine.clone();
        let server_task = tokio::spawn(async move {
            let tls_stream = s_engine.accept(server_io).await.unwrap().stream;
            let info = TlsServerEngine::extract_handshake_info(&tls_stream);
            assert_eq!(info.sni.as_deref(), Some("api.example.com"));
            assert_eq!(info.alpn.as_deref(), Some("h2"));
            tls_stream
        });

        let server_name = ServerName::try_from("api.example.com".to_string()).unwrap();
        let client_stream = client_connector_h2
            .connect(server_name, client_io)
            .await
            .unwrap();
        assert_eq!(
            client_stream.get_ref().1.alpn_protocol(),
            Some(b"h2".as_slice())
        );
        let _server_tls = server_task.await.unwrap();
    }

    {
        let (client_io, server_io) = duplex(65536);
        let s_engine = server_engine.clone();
        let server_task = tokio::spawn(async move {
            let tls_stream = s_engine.accept(server_io).await.unwrap().stream;
            let info = TlsServerEngine::extract_handshake_info(&tls_stream);
            assert_eq!(info.sni.as_deref(), Some("legacy.example.com"));
            assert_eq!(info.alpn.as_deref(), Some("http/1.1"));
            tls_stream
        });

        let server_name = ServerName::try_from("legacy.example.com".to_string()).unwrap();
        let client_stream = client_connector_h1
            .connect(server_name, client_io)
            .await
            .unwrap();
        assert_eq!(
            client_stream.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice())
        );
        let _server_tls = server_task.await.unwrap();
    }
}

struct TrickleIo<IO> {
    inner: IO,
    max_write_chunk: usize,
}

impl<IO: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for TrickleIo<IO> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<IO: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for TrickleIo<IO> {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let chunk = buf.len().min(this.max_write_chunk);
        match std::pin::Pin::new(&mut this.inner).poll_write(cx, &buf[..chunk]) {
            std::task::Poll::Ready(Ok(n)) if chunk < buf.len() => {
                cx.waker().wake_by_ref();
                std::task::Poll::Ready(Ok(n))
            }
            other => other,
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[tokio::test]
async fn ja4_fragmented_tcp() {
    let (cert_pem, key_pem) = make_test_cert(vec!["frag.example.com".into()]);
    let server_config = ServerTlsConfig {
        sni: vec!["frag.example.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["http/1.1".into()],
        cert_pem: cert_pem.clone(),
        key_pem,
        client_ca_pem: None,
    };

    let server_engine = TlsServerEngine::new(&[server_config]).unwrap();
    let connector = make_client_connector(&cert_pem, Some(vec!["http/1.1"]));
    let server_name = ServerName::try_from("frag.example.com".to_string()).unwrap();

    let baseline_ja4 = {
        let (client_io, server_io) = duplex(65536);
        let se = server_engine.clone();
        let srv = tokio::spawn(async move { se.accept(server_io).await.unwrap().ja4 });
        let _c = connector
            .connect(server_name.clone(), client_io)
            .await
            .unwrap();
        srv.await.unwrap()
    };
    assert_ne!(baseline_ja4, 0);

    let (client_io, server_io) = duplex(65536);
    let se = server_engine.clone();
    let srv = tokio::spawn(async move {
        let mut acc = se.accept(server_io).await.unwrap();
        let mut buf = [0u8; 4];
        acc.stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        acc.stream.write_all(b"pong").await.unwrap();
        acc.stream.flush().await.unwrap();
        acc.ja4
    });

    let trickle = TrickleIo {
        inner: client_io,
        max_write_chunk: 10,
    };
    let mut client_tls = connector.connect(server_name, trickle).await.unwrap();
    client_tls.write_all(b"ping").await.unwrap();
    client_tls.flush().await.unwrap();
    let mut resp = [0u8; 4];
    client_tls.read_exact(&mut resp).await.unwrap();
    assert_eq!(&resp, b"pong");

    assert_eq!(srv.await.unwrap(), baseline_ja4);
}
