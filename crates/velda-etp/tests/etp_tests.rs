use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, UdpSocket};
use velda_etp::aws_elasticache::AwsElastiCacheEtp;
use velda_etp::connect::EtpStream;
use velda_etp::gcp_memorystore::GcpMemorystoreEtp;
use velda_etp::loki::LokiConn;
use velda_etp::mysql::MysqlEtp;
use velda_etp::nats::NatsEtp;
use velda_etp::otlp::{OtlpConn, OtlpEtp};
use velda_etp::postgres::PostgresEtp;
use velda_etp::redis::{RedisEtp, RedisMode};
use velda_etp::registry::{build_instance, build_registry, reconcile, warm_instance_lane};
use velda_etp::{
    EtpBackend, EtpEntryConfig, EtpError, EtpKind, EtpPoolSettings, EtpRegistry, EtpTlsConfig,
    EtpTlsVersion, EtpTransportSecurity,
};

fn make_entry(
    id: &str,
    kind: EtpKind,
    port: u16,
    prewarm: usize,
    extra: serde_json::Value,
) -> EtpEntryConfig {
    let mut settings = serde_json::json!({ "host": "127.0.0.1", "port": port });
    if let (Some(base), Some(ext)) = (settings.as_object_mut(), extra.as_object()) {
        for (k, v) in ext {
            base.insert(k.clone(), v.clone());
        }
    }
    EtpEntryConfig {
        id: id.to_string(),
        kind,
        security: EtpTransportSecurity::Plain,
        pool: EtpPoolSettings {
            prewarm,
            connect_timeout_ms: 2000,
            idle_timeout_ms: 60_000,
        },
        tls: None,
        settings,
    }
}

struct TestCert {
    cert_pem: String,
    key_pem: String,
    certs: Vec<rustls::pki_types::CertificateDer<'static>>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
}

fn gen_cert(san: &str) -> TestCert {
    let cert = rcgen::generate_simple_self_signed(vec![san.to_string()]).unwrap();
    let cert_pem = cert.cert.pem();
    let key_pem = cert.signing_key.serialize_pem();
    let certs = rustls_pemfile::certs(&mut std::io::BufReader::new(cert_pem.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut std::io::BufReader::new(key_pem.as_bytes()))
        .unwrap()
        .unwrap();
    TestCert {
        cert_pem,
        key_pem,
        certs,
        key,
    }
}

fn make_tls_acceptor(tc: TestCert) -> tokio_rustls::TlsAcceptor {
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(tc.certs, tc.key)
    .unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(cfg))
}

#[test]
fn config_validation_and_fingerprint() {
    for kind in [
        EtpKind::Redis,
        EtpKind::ClickHouse,
        EtpKind::S3,
        EtpKind::Loki,
        EtpKind::Elasticsearch,
        EtpKind::Otlp,
        EtpKind::Kafka,
        EtpKind::Statsd,
        EtpKind::Vault,
        EtpKind::Postgres,
        EtpKind::MySql,
        EtpKind::Zenon,
        EtpKind::Nats,
        EtpKind::Valkey,
        EtpKind::Dragonfly,
        EtpKind::AwsElastiCache,
        EtpKind::GcpMemorystore,
        EtpKind::Upstash,
    ] {
        assert_eq!(EtpKind::from_str(kind.as_str()), Some(kind));
    }

    let a = make_entry(
        "r1",
        EtpKind::Redis,
        6379,
        4,
        serde_json::json!({ "db": 0 }),
    );
    let b = EtpEntryConfig {
        settings: serde_json::json!({ "db": 0, "port": 6379, "host": "127.0.0.1" }),
        ..a.clone()
    };
    assert_eq!(a.fingerprint(), b.fingerprint());

    let mut diff_pool = a.clone();
    diff_pool.pool.prewarm = 8;
    assert_ne!(a.fingerprint(), diff_pool.fingerprint());

    assert!(
        make_entry("ok-0", EtpKind::Otlp, 4317, 0, serde_json::json!({}))
            .validate()
            .is_ok()
    );
    assert!(
        make_entry("ok-64", EtpKind::Otlp, 4317, 64, serde_json::json!({}))
            .validate()
            .is_ok()
    );
    assert!(
        make_entry("bad-65", EtpKind::Otlp, 4317, 65, serde_json::json!({}))
            .validate()
            .is_err()
    );

    let missing_sec =
        serde_json::json!({ "id": "x", "kind": "redis", "settings": { "host": "127.0.0.1" } });
    assert!(serde_json::from_value::<EtpEntryConfig>(missing_sec).is_err());

    let mut plain_tls = a.clone();
    plain_tls.tls = Some(EtpTlsConfig::default());
    assert!(build_instance(&plain_tls).is_err());

    let tc = gen_cert("client.local");
    let mut tls_with_cli = make_entry("t", EtpKind::Otlp, 443, 1, serde_json::json!({}));
    tls_with_cli.security = EtpTransportSecurity::Tls;
    tls_with_cli.tls = Some(EtpTlsConfig {
        client_cert_pem: Some(tc.cert_pem),
        client_key_pem: Some(tc.key_pem),
        ..Default::default()
    });
    assert!(build_instance(&tls_with_cli).is_err());

    let mut mtls_no_tls = make_entry("m", EtpKind::Otlp, 443, 1, serde_json::json!({}));
    mtls_no_tls.security = EtpTransportSecurity::Mtls;
    assert!(build_instance(&mtls_no_tls).is_err());

    for (kind, sec) in [
        (EtpKind::Statsd, EtpTransportSecurity::Tls),
        (EtpKind::Postgres, EtpTransportSecurity::Tls),
        (EtpKind::MySql, EtpTransportSecurity::Tls),
        (EtpKind::Zenon, EtpTransportSecurity::StartTls),
        (EtpKind::Nats, EtpTransportSecurity::Tls),
        (EtpKind::Redis, EtpTransportSecurity::StartTls),
    ] {
        let mut bad = make_entry("bad", kind, 1234, 1, serde_json::json!({}));
        bad.security = sec;
        assert!(build_instance(&bad).is_err());
    }

    for bad_settings in [
        serde_json::json!({ "endpoint": "https://127.0.0.1:443" }),
        serde_json::json!({ "host": "https://127.0.0.1" }),
        serde_json::json!({ "host": "127.0.0.1:4318" }),
        serde_json::json!({ "host": "127.0.0.1", "base_path": "https://evil.local/p" }),
    ] {
        let bad = EtpEntryConfig {
            settings: bad_settings,
            ..a.clone()
        };
        assert!(bad.validate().is_err());
    }
}

#[tokio::test]
async fn redis_pool_lifecycle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let pings = Arc::new(AtomicUsize::new(0));
    let acc_c = Arc::clone(&accepted);
    let pings_c = Arc::clone(&pings);

    let srv = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            acc_c.fetch_add(1, Ordering::SeqCst);
            let pings_c = Arc::clone(&pings_c);
            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let mut authed = false;
                let mut db = 0u16;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 || !line.starts_with('*')
                    {
                        break;
                    }
                    let argc: usize = line[1..].trim().parse().unwrap_or(0);
                    let mut args = Vec::with_capacity(argc);
                    for _ in 0..argc {
                        let mut ll = String::new();
                        if reader.read_line(&mut ll).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let len: usize = ll[1..].trim().parse().unwrap_or(0);
                        let mut buf = vec![0u8; len + 2];
                        if reader.read_exact(&mut buf).await.is_err() {
                            return;
                        }
                        args.push(String::from_utf8_lossy(&buf[..len]).into_owned());
                    }
                    match args.first().map(|s| s.to_ascii_uppercase()).as_deref() {
                        Some("AUTH") if args.last().map(String::as_str) == Some("s3cr3t") => {
                            authed = true;
                            let _ = w.write_all(b"+OK\r\n").await;
                        }
                        Some("SELECT")
                            if authed && args.get(1).map(String::as_str) == Some("2") =>
                        {
                            db = 2;
                            let _ = w.write_all(b"+OK\r\n").await;
                        }
                        Some("PING") => {
                            if pings_c.fetch_add(1, Ordering::SeqCst) == 0 {
                                return;
                            }
                            let reply = if authed && db == 2 {
                                b"+PONG\r\n".as_slice()
                            } else {
                                b"-NOAUTH\r\n".as_slice()
                            };
                            let _ = w.write_all(reply).await;
                        }
                        _ => {
                            let _ = w.write_all(b"-ERR\r\n").await;
                        }
                    }
                    let _ = w.flush().await;
                }
            });
        }
    });

    let entry = make_entry(
        "redis-auth",
        EtpKind::Redis,
        port,
        2,
        serde_json::json!({ "username": "velda", "password": "s3cr3t", "db": 2 }),
    );
    let reg = build_registry(&[entry]).unwrap();
    let inst = &reg.entries["redis-auth"];
    warm_instance_lane(inst, 0).await.unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 2);

    let EtpBackend::Redis(redis) = &inst.backend else {
        panic!("expected Redis");
    };
    {
        let mut lease = redis.acquire().await.unwrap();
        lease.write_all(b"*1\r\n$4\r\nPING\r\n").await.unwrap();
        let mut pong = [0u8; 7];
        assert!(lease.read_exact(&mut pong).await.is_err());

        lease.reconnect().await.unwrap();
        assert_eq!(accepted.load(Ordering::SeqCst), 3);
        lease.write_all(b"*1\r\n$4\r\nPING\r\n").await.unwrap();
        lease.read_exact(&mut pong).await.unwrap();
        assert_eq!(&pong, b"+PONG\r\n");
    }
    {
        let mut lease = redis.try_acquire().expect("warm slot");
        lease.recreate_in_background();
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 3);
    reg.prewarm_lane(0).await;
    assert_eq!(accepted.load(Ordering::SeqCst), 4);
    srv.abort();
}

#[tokio::test]
async fn redis_cluster_routing() {
    let bad = make_entry(
        "bad-db",
        EtpKind::Redis,
        6379,
        1,
        serde_json::json!({ "mode": "cluster", "db": 2 }),
    );
    assert!(RedisEtp::from_entry(&bad).is_err());

    let l0 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p0 = l0.local_addr().unwrap().port();
    let l1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p1 = l1.local_addr().unwrap().port();

    let spawn_shard = |listener: TcpListener, tag: &'static str| {
        tokio::spawn(async move {
            let slots = format!(
                "*2\r\n*3\r\n:0\r\n:8191\r\n*2\r\n$9\r\n127.0.0.1\r\n:{p0}\r\n\
                 *3\r\n:8192\r\n:16383\r\n*2\r\n$9\r\n127.0.0.1\r\n:{p1}\r\n"
            );
            while let Ok((mut s, _)) = listener.accept().await {
                let slots = slots.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        let msg = String::from_utf8_lossy(&buf[..n]);
                        let reply = if msg.contains("SLOTS") {
                            slots.clone()
                        } else if msg.contains("WHOAMI") {
                            format!("${}\r\n{tag}\r\n", tag.len())
                        } else {
                            "+OK\r\n".to_string()
                        };
                        let _ = s.write_all(reply.as_bytes()).await;
                    }
                });
            }
        })
    };
    let s0 = spawn_shard(l0, "node0");
    let s1 = spawn_shard(l1, "node1");

    let entry = make_entry(
        "redis-cluster",
        EtpKind::Redis,
        p0,
        1,
        serde_json::json!({ "mode": "cluster", "seed_nodes": [format!("127.0.0.1:{p0}")], "password": "pw" }),
    );
    let redis = Arc::new(RedisEtp::from_entry(&entry).unwrap());
    assert_eq!(redis.config.mode, RedisMode::Cluster);
    redis.warm_lane(0).await.unwrap();

    for (slot, expected) in [(100u16, b"$5\r\nnode0\r\n"), (12000u16, b"$5\r\nnode1\r\n")] {
        let mut lease = redis.acquire_for_slot(slot).await.unwrap();
        lease.write_all(b"*1\r\n$6\r\nWHOAMI\r\n").await.unwrap();
        let mut buf = [0u8; 11];
        lease.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, expected);
    }

    let moved_idx = redis.report_moved(100, &format!("127.0.0.1:{p1}")).unwrap();
    assert_eq!(redis.cluster_node_for_slot(100), Some(moved_idx));
    s0.abort();
    s1.abort();
}

#[tokio::test]
async fn kv_iam_auth_flows() {
    let bad_aws = make_entry(
        "aws-bad",
        EtpKind::AwsElastiCache,
        6379,
        1,
        serde_json::json!({
            "region": "us-east-1", "replication_group_id": "rg", "username": "u",
            "access_key_id": "AKIA", "secret_access_key": "SEC", "password": "forbidden"
        }),
    );
    assert!(AwsElastiCacheEtp::from_entry(&bad_aws).is_err());

    let bad_gcp = make_entry(
        "gcp-bad",
        EtpKind::GcpMemorystore,
        6379,
        1,
        serde_json::json!({ "iam_token_endpoint": "http://127.0.0.1:8080/t", "password": "forbidden" }),
    );
    assert!(GcpMemorystoreEtp::from_entry(&bad_gcp).is_err());

    let auth_log = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let log_c = Arc::clone(&auth_log);
    let resp_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resp_port = resp_l.local_addr().unwrap().port();
    let resp_srv = tokio::spawn(async move {
        while let Ok((mut s, _)) = resp_l.accept().await {
            let log = Arc::clone(&log_c);
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                if let Ok(n) = s.read(&mut buf).await
                    && n > 0
                {
                    log.lock()
                        .await
                        .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                    let _ = s.write_all(b"+OK\r\n").await;
                }
            });
        }
    });

    let meta_calls = Arc::new(AtomicUsize::new(0));
    let meta_c = Arc::clone(&meta_calls);
    let meta_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let meta_port = meta_l.local_addr().unwrap().port();
    let meta_srv = tokio::spawn(async move {
        while let Ok((mut s, _)) = meta_l.accept().await {
            let c = Arc::clone(&meta_c);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).await.unwrap_or(0);
                if String::from_utf8_lossy(&buf[..n]).contains("Metadata-Flavor: Google") {
                    c.fetch_add(1, Ordering::SeqCst);
                    let body = r#"{"access_token":"ya29.mock-gcp","expires_in":3600}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
        }
    });

    let reg = build_registry(&[
        make_entry(
            "aws",
            EtpKind::AwsElastiCache,
            resp_port,
            1,
            serde_json::json!({
                "region": "us-east-1", "replication_group_id": "velda-rg",
                "username": "velda_edge", "access_key_id": "AKIA", "secret_access_key": "SEC"
            }),
        ),
        make_entry(
            "gcp",
            EtpKind::GcpMemorystore,
            resp_port,
            1,
            serde_json::json!({ "username": "gcp-user", "iam_token_endpoint": format!("http://127.0.0.1:{meta_port}/token") }),
        ),
    ])
    .unwrap();

    let EtpBackend::AwsElastiCache(aws) = &reg.entries["aws"].backend else {
        panic!()
    };
    let EtpBackend::GcpMemorystore(gcp) = &reg.entries["gcp"].backend else {
        panic!()
    };

    let _a = aws.acquire().await.unwrap();
    let g = gcp.acquire().await.unwrap();
    drop(g);
    gcp.warm_lane(0).await.unwrap();
    assert_eq!(meta_calls.load(Ordering::SeqCst), 1);

    let logs = auth_log.lock().await;
    assert!(
        logs.iter()
            .any(|s| s.contains("velda-rg/?Action=connect&User=velda_edge"))
    );
    assert!(
        logs.iter()
            .any(|s| s.contains("gcp-user") && s.contains("ya29.mock-gcp"))
    );

    resp_srv.abort();
    meta_srv.abort();
}

#[tokio::test]
async fn statsd_udp_pool() {
    let srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = srv.local_addr().unwrap().port();
    let entry = make_entry(
        "sd",
        EtpKind::Statsd,
        port,
        1,
        serde_json::json!({ "flavor": "dogstatsd" }),
    );
    let reg = build_registry(&[entry]).unwrap();
    reg.prewarm_lane(0).await;

    let EtpBackend::Statsd(statsd) = &reg.entries["sd"].backend else {
        panic!()
    };
    let mut lease = statsd.acquire().await.unwrap();
    lease.send(b"velda.req:1|c").await.unwrap();
    let mut buf = [0u8; 32];
    let (n, _) = srv.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..n], b"velda.req:1|c");

    lease.reconnect().await.unwrap();
    lease.send(b"velda.ok:1|c").await.unwrap();
    let (n2, _) = srv.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..n2], b"velda.ok:1|c");
    lease.recreate_in_background();
}

#[tokio::test]
async fn reconcile_pools() {
    async fn spawn_echo() -> (u16, tokio::task::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let h = tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 64];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (port, h)
    }

    let (pa, ha) = spawn_echo().await;
    let (pb1, hb1) = spawn_echo().await;
    let (pb2, hb2) = spawn_echo().await;

    let reg1 = reconcile(
        &EtpRegistry::default(),
        &[
            make_entry("s3", EtpKind::S3, pa, 1, serde_json::json!({})),
            make_entry("loki", EtpKind::Loki, pb1, 1, serde_json::json!({})),
        ],
    )
    .unwrap();
    reg1.prewarm_lane(0).await;
    let s3_ptr = Arc::as_ptr(&reg1.entries["s3"]);
    let loki_ptr = Arc::as_ptr(&reg1.entries["loki"]);

    let EtpBackend::Loki(loki1) = &reg1.entries["loki"].backend else {
        panic!()
    };
    let mut inflight = loki1.acquire().await.unwrap();

    let reg2 = reconcile(
        &reg1,
        &[
            make_entry("s3", EtpKind::S3, pa, 1, serde_json::json!({})),
            make_entry("loki", EtpKind::Loki, pb2, 1, serde_json::json!({})),
        ],
    )
    .unwrap();
    reg2.prewarm_lane(0).await;

    assert_eq!(s3_ptr, Arc::as_ptr(&reg2.entries["s3"]));
    assert_ne!(loki_ptr, Arc::as_ptr(&reg2.entries["loki"]));

    let LokiConn::Http(ref mut old_s) = *inflight else {
        panic!()
    };
    old_s.write_all(b"old").await.unwrap();
    let mut buf = [0u8; 3];
    old_s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"old");

    let EtpBackend::Loki(loki2) = &reg2.entries["loki"].backend else {
        panic!()
    };
    let mut fresh = loki2.acquire().await.unwrap();
    let LokiConn::Http(ref mut new_s) = *fresh else {
        panic!()
    };
    new_s.write_all(b"new").await.unwrap();
    new_s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"new");

    ha.abort();
    hb1.abort();
    hb2.abort();
}

#[tokio::test]
async fn tls_and_mtls() {
    let srv_tc = gen_cert("localhost");
    let srv_pem = srv_tc.cert_pem.clone();
    let acceptor = make_tls_acceptor(srv_tc);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let srv = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acc = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acc.accept(tcp).await {
                    let tag = match tls.get_ref().1.protocol_version().unwrap() {
                        rustls::ProtocolVersion::TLSv1_2 => *b"12",
                        rustls::ProtocolVersion::TLSv1_3 => *b"13",
                        _ => *b"00",
                    };
                    let _ = tls.write_all(&tag).await;
                }
            });
        }
    });

    for (ver, expected) in [(EtpTlsVersion::Tls12, b"12"), (EtpTlsVersion::Tls13, b"13")] {
        let mut entry = make_entry("tls", EtpKind::Otlp, port, 1, serde_json::json!({}));
        entry.security = EtpTransportSecurity::Tls;
        entry.tls = Some(EtpTlsConfig {
            ca_cert_pem: Some(srv_pem.clone()),
            server_name: Some("localhost".into()),
            tls_version: ver,
            ..Default::default()
        });
        let pool = Arc::new(OtlpEtp::from_entry(&entry).unwrap());
        let mut lease = pool.acquire().await.unwrap();
        let mut buf = [0u8; 2];
        let OtlpConn::Http(ref mut s) = *lease else {
            panic!()
        };
        assert!(s.is_tls());
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, expected);
    }
    srv.abort();

    let m_srv_tc = gen_cert("localhost");
    let m_cli_tc = gen_cert("velda-client");
    let mut client_roots = rustls::RootCertStore::empty();
    for c in &m_cli_tc.certs {
        client_roots.add(c.clone()).unwrap();
    }
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(client_roots),
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    )
    .build()
    .unwrap();
    let m_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_client_cert_verifier(verifier)
    .with_single_cert(m_srv_tc.certs, m_srv_tc.key)
    .unwrap();
    let m_acc = tokio_rustls::TlsAcceptor::from(Arc::new(m_cfg));
    let ml = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mport = ml.local_addr().unwrap().port();
    let msrv = tokio::spawn(async move {
        while let Ok((tcp, _)) = ml.accept().await {
            let acc = m_acc.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acc.accept(tcp).await {
                    let mut buf = [0u8; 4];
                    if tls.read_exact(&mut buf).await.is_ok() {
                        let _ = tls.write_all(&buf).await;
                    }
                }
            });
        }
    });

    let mut mtls = make_entry("mtls", EtpKind::Otlp, mport, 1, serde_json::json!({}));
    mtls.security = EtpTransportSecurity::Mtls;
    mtls.tls = Some(EtpTlsConfig {
        ca_cert_pem: Some(m_srv_tc.cert_pem.clone()),
        client_cert_pem: Some(m_cli_tc.cert_pem),
        client_key_pem: Some(m_cli_tc.key_pem),
        server_name: Some("localhost".into()),
        ..Default::default()
    });
    let mpool = Arc::new(OtlpEtp::from_entry(&mtls).unwrap());
    let mut lease = mpool.acquire().await.unwrap();
    let OtlpConn::Http(ref mut s) = *lease else {
        panic!()
    };
    s.write_all(b"mtls").await.unwrap();
    let mut resp = [0u8; 4];
    s.read_exact(&mut resp).await.unwrap();
    assert_eq!(&resp, b"mtls");

    let mut no_cli = make_entry("nocli", EtpKind::Otlp, mport, 1, serde_json::json!({}));
    no_cli.security = EtpTransportSecurity::Tls;
    no_cli.tls = Some(EtpTlsConfig {
        ca_cert_pem: Some(m_srv_tc.cert_pem),
        server_name: Some("localhost".into()),
        ..Default::default()
    });
    let npool = Arc::new(OtlpEtp::from_entry(&no_cli).unwrap());
    let mut bad = npool.acquire().await.unwrap();
    let OtlpConn::Http(ref mut bs) = *bad else {
        panic!()
    };
    let _ = bs.write_all(b"ping").await;
    assert!(bs.read_exact(&mut resp).await.is_err());

    msrv.abort();
}

#[tokio::test]
async fn tls_pinning() {
    let tc = gen_cert("127.0.0.1");
    let digest = ring::digest::digest(&ring::digest::SHA256, tc.certs[0].as_ref());
    let good_hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let mut bad_bytes = digest.as_ref().to_vec();
    bad_bytes[0] ^= 1;
    let bad_hex: String = bad_bytes.iter().map(|b| format!("{b:02x}")).collect();

    let acc = make_tls_acceptor(tc);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        for _ in 0..2 {
            let (tcp, _) = l.accept().await.unwrap();
            if let Ok(mut tls) = acc.accept(tcp).await {
                let mut b = [0u8; 4];
                if tls.read_exact(&mut b).await.is_ok() {
                    let _ = tls.write_all(&b).await;
                }
            }
        }
    });

    let sni = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
    let ok_cfg = EtpTlsConfig {
        pinned_cert_sha256: Some(format!("sha256:{good_hex}")),
        ..Default::default()
    }
    .build_client_config()
    .unwrap();
    let mut s = EtpStream::connect(
        "127.0.0.1",
        port,
        Some(&(ok_cfg, sni.clone())),
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    s.write_all(b"ping").await.unwrap();
    let mut r = [0u8; 4];
    s.read_exact(&mut r).await.unwrap();
    assert_eq!(&r, b"ping");

    let bad_cfg = EtpTlsConfig {
        pinned_cert_sha256: Some(bad_hex),
        ..Default::default()
    }
    .build_client_config()
    .unwrap();
    let err = EtpStream::connect(
        "127.0.0.1",
        port,
        Some(&(bad_cfg, sni)),
        Duration::from_secs(2),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, EtpError::Tls(_)));
    srv.abort();
}

#[tokio::test]
async fn vault_approle_token() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_c = Arc::clone(&calls);

    let srv = tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let c = Arc::clone(&calls_c);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).await.unwrap_or(0);
                if String::from_utf8_lossy(&buf[..n]).starts_with("POST /v1/auth/approle/login") {
                    let k = c.fetch_add(1, Ordering::SeqCst) + 1;
                    let body =
                        format!(r#"{{"auth":{{"client_token":"hvs.{k}","lease_duration":300}}}}"#);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
        }
    });

    let cfg = make_entry(
        "vault",
        EtpKind::Vault,
        port,
        1,
        serde_json::json!({ "auth": { "type": "app_role", "role_id": "r", "secret_id": "s" } }),
    );
    let reg = build_registry(&[cfg]).unwrap();
    let EtpBackend::Vault(vault) = &reg.entries["vault"].backend else {
        panic!()
    };

    assert_eq!(
        vault.resolve_token().await.unwrap().as_deref(),
        Some("hvs.1")
    );
    assert_eq!(
        vault.resolve_token().await.unwrap().as_deref(),
        Some("hvs.1")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    vault.invalidate_token().await;
    assert_eq!(
        vault.resolve_token().await.unwrap().as_deref(),
        Some("hvs.2")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    srv.abort();
}

#[tokio::test]
async fn db_starttls_and_auth() {
    let tc = gen_cert("localhost");
    let cert_pem = tc.cert_pem.clone();
    let acceptor = make_tls_acceptor(tc);

    let pg_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pg_port = pg_l.local_addr().unwrap().port();
    let pg_acc = acceptor.clone();
    let pg_srv = tokio::spawn(async move {
        let (mut tcp, _) = pg_l.accept().await.unwrap();
        let mut ssl_req = [0u8; 8];
        tcp.read_exact(&mut ssl_req).await.unwrap();
        assert_eq!(ssl_req, [0, 0, 0, 8, 4, 0xd2, 0x16, 0x2f]);
        tcp.write_all(b"S").await.unwrap();
        let mut tls = pg_acc.accept(tcp).await.unwrap();
        let mut len_buf = [0u8; 4];
        tls.read_exact(&mut len_buf).await.unwrap();
        let mut rest = vec![0u8; u32::from_be_bytes(len_buf) as usize - 4];
        tls.read_exact(&mut rest).await.unwrap();
        tls.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 3])
            .await
            .unwrap();
        let mut ph = [0u8; 5];
        tls.read_exact(&mut ph).await.unwrap();
        let mut pb = vec![0u8; u32::from_be_bytes([ph[1], ph[2], ph[3], ph[4]]) as usize - 4];
        tls.read_exact(&mut pb).await.unwrap();
        tls.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I'])
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });

    let my_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let my_port = my_l.local_addr().unwrap().port();
    let my_acc = acceptor.clone();
    let my_srv = tokio::spawn(async move {
        let (mut tcp, _) = my_l.accept().await.unwrap();
        let mut hs = vec![0x0a];
        hs.extend_from_slice(b"8.0\0");
        hs.extend_from_slice(&1u32.to_le_bytes());
        hs.extend_from_slice(&[0x11u8; 8]);
        hs.push(0);
        hs.extend_from_slice(&0xffffu16.to_le_bytes());
        hs.push(45);
        hs.extend_from_slice(&2u16.to_le_bytes());
        hs.extend_from_slice(&0x0008u16.to_le_bytes());
        hs.push(21);
        hs.extend_from_slice(&[0u8; 10]);
        hs.extend_from_slice(&[0x22u8; 12]);
        hs.push(0);
        hs.extend_from_slice(b"mysql_native_password\0");
        let len = hs.len() as u32;
        tcp.write_all(&[(len & 0xff) as u8, ((len >> 8) & 0xff) as u8, 0, 0])
            .await
            .unwrap();
        tcp.write_all(&hs).await.unwrap();
        let mut hdr = [0u8; 36];
        tcp.read_exact(&mut hdr).await.unwrap();
        let mut tls = my_acc.accept(tcp).await.unwrap();
        let mut ah = [0u8; 4];
        tls.read_exact(&mut ah).await.unwrap();
        let mut ab = vec![0u8; (ah[0] as usize) | ((ah[1] as usize) << 8)];
        tls.read_exact(&mut ab).await.unwrap();
        tls.write_all(&[7, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0])
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });

    let nats_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nats_port = nats_l.local_addr().unwrap().port();
    let nats_srv = tokio::spawn(async move {
        let (mut tcp, _) = nats_l.accept().await.unwrap();
        tcp.write_all(b"INFO {\"tls_required\":true}\r\n")
            .await
            .unwrap();
        let mut tls = acceptor.accept(tcp).await.unwrap();
        let mut buf = [0u8; 256];
        let n = tls.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("CONNECT "));
        tls.write_all(b"PONG\r\n").await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });

    let tls = Some(EtpTlsConfig {
        ca_cert_pem: Some(cert_pem),
        server_name: Some("localhost".into()),
        ..Default::default()
    });

    let mut pg_e = make_entry(
        "pg",
        EtpKind::Postgres,
        pg_port,
        1,
        serde_json::json!({ "password": "pw" }),
    );
    pg_e.security = EtpTransportSecurity::StartTls;
    pg_e.tls = tls.clone();
    assert!(
        Arc::new(PostgresEtp::from_entry(&pg_e).unwrap())
            .acquire()
            .await
            .unwrap()
            .is_tls()
    );

    let mut my_e = make_entry(
        "my",
        EtpKind::MySql,
        my_port,
        1,
        serde_json::json!({ "password": "pw" }),
    );
    my_e.security = EtpTransportSecurity::StartTls;
    my_e.tls = tls.clone();
    assert!(
        Arc::new(MysqlEtp::from_entry(&my_e).unwrap())
            .acquire()
            .await
            .unwrap()
            .is_tls()
    );

    let mut nats_e = make_entry(
        "nats",
        EtpKind::Nats,
        nats_port,
        1,
        serde_json::json!({ "token": "t" }),
    );
    nats_e.security = EtpTransportSecurity::StartTls;
    nats_e.tls = tls;
    assert!(
        Arc::new(NatsEtp::from_entry(&nats_e).unwrap())
            .acquire()
            .await
            .unwrap()
            .is_tls()
    );

    pg_srv.abort();
    my_srv.abort();
    nats_srv.abort();
}

#[tokio::test]
async fn prewarm_and_pool_reuse() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let srv = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _hold = stream;
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
        }
    });

    let zero_prewarm = EtpPoolSettings {
        prewarm: 0,
        connect_timeout_ms: 2000,
        idle_timeout_ms: 60_000,
    };
    let pool0 = Arc::new(
        velda_etp::StreamPool::new("faas-zero", "127.0.0.1", port, None, &zero_prewarm).unwrap(),
    );
    pool0.warm_lane(0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(accepts.load(Ordering::SeqCst), 0);

    let l1 = pool0.acquire().await.unwrap();
    drop(l1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(accepts.load(Ordering::SeqCst), 1);

    let l2 = pool0.acquire().await.unwrap();
    drop(l2);
    assert_eq!(accepts.load(Ordering::SeqCst), 1);

    let partial_prewarm = EtpPoolSettings {
        prewarm: 2,
        connect_timeout_ms: 2000,
        idle_timeout_ms: 60_000,
    };
    let pool2 = Arc::new(
        velda_etp::StreamPool::new("faas-two", "127.0.0.1", port, None, &partial_prewarm).unwrap(),
    );
    pool2.warm_lane(0).await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(accepts.load(Ordering::SeqCst), 3);

    let bad_entry = EtpEntryConfig {
        id: "bad-prewarm".into(),
        kind: EtpKind::HttpFaas,
        security: EtpTransportSecurity::Plain,
        pool: EtpPoolSettings {
            prewarm: 65,
            connect_timeout_ms: 2000,
            idle_timeout_ms: 60_000,
        },
        tls: None,
        settings: serde_json::json!({ "host": "127.0.0.1", "port": port }),
    };
    assert!(bad_entry.validate().is_err());

    srv.abort();
}
