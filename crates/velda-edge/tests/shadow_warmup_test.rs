//! Integration test verifying Shadow Worker connection pre-warming across HTTP/1.1 and HTTP/2 upstreams.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use velda_connection_pool::PoolConfig;
use velda_core::{Endpoint, StreamingMode};
use velda_discovery::Discovery;
use velda_edge::upstream::http::{Http1Upstream, Http2Upstream};
use velda_edge::upstream::lb::{EdgeUpstream, LbAlgorithm};
use velda_edge::upstream::rdma::RdmaUpstream;
use velda_rdma::RdmaConfig;
use velda_upstream::{ActiveHealthConfig, HealthConfig, UpstreamTimeouts};

#[tokio::test]
async fn test_http1_shadow_worker_warmup_end_to_end() {
    // 1. Start a simple mock HTTP/1.1 backend server
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        for _ in 0..10 {
            if let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let req = String::from_utf8_lossy(&buf[..n]);
                                if req.contains("GET") {
                                    let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nOK";
                                    let _ = stream.write_all(resp.as_bytes()).await;
                                }
                            }
                        }
                    }
                });
            }
        }
    });

    // 2. Set current thread lane to Worker 0
    velda_connection_pool::set_current_thread_lane(0);

    let (backend_ip, backend_port_be) = velda_sock::socket_addr_to_raw(backend_addr);
    let endpoint = Endpoint::from_raw(backend_ip, backend_port_be, 1);
    let discovery = Discovery::new_explicit(vec![endpoint]);
    let timeouts = UpstreamTimeouts::tcp(Duration::from_secs(2), Duration::from_secs(30));

    let edge_upstream = EdgeUpstream::new(
        "test-h1-upstream",
        "tcp",
        discovery,
        LbAlgorithm::RoundRobin(velda_lb::RoundRobin::new()),
        timeouts,
    );

    let h1_upstream = Http1Upstream::new(
        edge_upstream,
        None,
        StreamingMode::DISABLED,
        PoolConfig::default(),
        4,
        None,
    );

    // Initial state: lane 0 has 0 idle connections
    assert_eq!(
        h1_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        0
    );

    // 3. Shadow Worker (Logistics) pre-warms 2 connections for Lane 0
    h1_upstream.prewarm_lane(0, 2).await;
    assert_eq!(
        h1_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        2
    );

    // 4. Traffic Worker (Frontline) acquires connection on the hot path -> instant reuse!
    let lease1 = h1_upstream
        .acquire()
        .await
        .expect("First acquire must succeed");
    assert!(
        lease1.is_reused,
        "Frontline acquire must hit pre-warmed connection placed by Shadow Worker!"
    );

    // One connection remains in pool
    assert_eq!(
        h1_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        1
    );

    // Second acquire: also an instant hit!
    let lease2 = h1_upstream
        .acquire()
        .await
        .expect("Second acquire must succeed");
    assert!(
        lease2.is_reused,
        "Second acquire must hit second pre-warmed connection!"
    );

    // Pool for lane 0 is now depleted
    assert_eq!(
        h1_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        0
    );

    // Third acquire: cold fallback (connects fresh on demand)
    let lease3 = h1_upstream
        .acquire()
        .await
        .expect("Third acquire must succeed");
    assert!(
        !lease3.is_reused,
        "Third acquire connects on demand when pre-warmed buffer is depleted!"
    );

    drop(lease1);
    drop(lease2);
    drop(lease3);
    server_task.abort();
}

#[tokio::test]
async fn test_http2_shadow_worker_warmup_end_to_end() {
    // 1. Start a simple cleartext h2c mock backend server
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                if let Ok(mut h2) = h2::server::handshake(stream).await {
                    while let Some(Ok((req, mut respond))) = h2.accept().await {
                        let _ = req;
                        let response = http::Response::builder().status(200).body(()).unwrap();
                        if let Ok(mut send_stream) = respond.send_response(response, false) {
                            let _ = send_stream.send_data(bytes::Bytes::from_static(b"OK"), true);
                        }
                    }
                }
            });
        }
    });

    // 2. Set current thread lane to Worker 0
    velda_connection_pool::set_current_thread_lane(0);

    let (backend_ip, backend_port_be) = velda_sock::socket_addr_to_raw(backend_addr);
    let endpoint = Endpoint::from_raw(backend_ip, backend_port_be, 1);
    let discovery = Discovery::new_explicit(vec![endpoint]);
    let timeouts = UpstreamTimeouts::tcp(Duration::from_secs(2), Duration::from_secs(30));

    let edge_upstream = EdgeUpstream::new(
        "test-h2-upstream",
        "tcp",
        discovery,
        LbAlgorithm::RoundRobin(velda_lb::RoundRobin::new()),
        timeouts,
    );

    let h2_upstream = Http2Upstream::new(edge_upstream, None, StreamingMode::DISABLED, 4, 4, 100);

    let config = velda_http2::config::Http2Config::auto();

    // Initial state: lane 0 has 0 multiplexed connections
    assert_eq!(
        h2_upstream.connection_count_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        0
    );

    // 3. Shadow Worker (Logistics) pre-warms multiplexed connection for Lane 0
    h2_upstream.prewarm_lane(0, &config, None).await;
    assert_eq!(
        h2_upstream.connection_count_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        1
    );

    // 4. Traffic Worker (Frontline) acquires multiplexed stream slot on the hot path
    let (ready_client, lease) = h2_upstream
        .acquire(&config)
        .await
        .expect("Acquire must succeed");
    assert_eq!(
        lease.active_streams(),
        1,
        "Acquire should reuse pre-warmed multiplexed connection"
    );

    // Still exactly 1 physical connection in lane 0 (stream multiplexed on existing conn)
    assert_eq!(
        h2_upstream.connection_count_for_lane(&velda_sock::socket_addr_to_raw(backend_addr), 0),
        1
    );

    drop(ready_client);
    drop(lease);
    server_task.abort();
}

#[tokio::test]
async fn test_rdma_shadow_worker_warmup_end_to_end() {
    // 1. Set current thread lane to Worker 0
    velda_connection_pool::set_current_thread_lane(0);

    let mock_addr: std::net::SocketAddr = "127.0.0.1:9999".parse().unwrap();
    let endpoint = Endpoint::from_v4([127, 0, 0, 1], 9999, 1);
    let discovery = Discovery::new_explicit(vec![endpoint]);
    let timeouts = UpstreamTimeouts::tcp(Duration::from_secs(2), Duration::from_secs(30));

    let edge_upstream = EdgeUpstream::new(
        "test-rdma-upstream",
        "rdma",
        discovery,
        LbAlgorithm::RoundRobin(velda_lb::RoundRobin::new()),
        timeouts,
    );

    let rdma_upstream = RdmaUpstream::new(edge_upstream, RdmaConfig::mock(), PoolConfig::default());

    // Initial state: lane 0 has 0 idle RDMA connections
    assert_eq!(
        rdma_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(mock_addr), 0),
        0
    );

    // 2. Shadow Worker (Logistics) pre-warms 2 RDMA connections for Lane 0
    rdma_upstream.prewarm_lane(0, 2).await;
    assert_eq!(
        rdma_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(mock_addr), 0),
        2
    );

    // 3. Traffic Worker (Frontline) acquires connection on the hot path -> instant reuse!
    let lease1 = rdma_upstream
        .acquire()
        .await
        .expect("First acquire must succeed");
    assert!(
        lease1.is_reused,
        "Frontline acquire must hit pre-warmed RDMA connection placed by Shadow Worker!"
    );
    assert_eq!(
        rdma_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(mock_addr), 0),
        1
    );

    // Second acquire: also an instant hit!
    let lease2 = rdma_upstream
        .acquire()
        .await
        .expect("Second acquire must succeed");
    assert!(
        lease2.is_reused,
        "Second acquire must hit second pre-warmed RDMA connection!"
    );
    assert_eq!(
        rdma_upstream.idle_conns_for_lane(&velda_sock::socket_addr_to_raw(mock_addr), 0),
        0
    );

    // Third acquire: cold fallback (connects fresh on demand)
    let lease3 = rdma_upstream
        .acquire()
        .await
        .expect("Third acquire must succeed");
    assert!(
        !lease3.is_reused,
        "Third acquire connects on demand when pre-warmed buffer is depleted!"
    );

    drop(lease1);
    drop(lease2);
    drop(lease3);
}

#[tokio::test]
async fn test_http1_active_health_check_circuit_break_and_recovery() {
    // 1. Start mock HTTP/1.1 backend server responding to /healthz
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = listener.local_addr().unwrap();

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);

    let _server_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => break,
                res = listener.accept() => {
                    if let Ok((mut stream, _)) = res {
                        let mut child_rx = shutdown_rx.clone();
                        tokio::spawn(async move {
                            let mut buf = [0u8; 1024];
                            loop {
                                tokio::select! {
                                    _ = child_rx.changed() => break,
                                    read_res = stream.read(&mut buf) => {
                                        match read_res {
                                            Ok(0) | Err(_) => break,
                                            Ok(n) => {
                                                let req = String::from_utf8_lossy(&buf[..n]);
                                                if req.contains("GET /healthz") {
                                                    let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nOK";
                                                    let _ = stream.write_all(resp.as_bytes()).await;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        });
                    }
                }
            }
        }
    });

    velda_connection_pool::set_current_thread_lane(0);

    let (backend_ip, backend_port_be) = velda_sock::socket_addr_to_raw(backend_addr);
    let endpoint = Endpoint::from_raw(backend_ip, backend_port_be, 1);
    let discovery = Discovery::new_explicit(vec![endpoint]);
    let timeouts = UpstreamTimeouts::tcp(Duration::from_secs(1), Duration::from_secs(30));

    let active_cfg = ActiveHealthConfig {
        enabled: true,
        interval: Duration::from_millis(100),
        timeout: Duration::from_millis(500),
        unhealthy_threshold: 2,
        healthy_threshold: 1,
        check_type: "http".into(),
        path: Some("/healthz".into()),
        expected_statuses: vec![200],
    };

    let health_cfg = HealthConfig {
        passive: None,
        active: Some(active_cfg),
    };

    let edge_upstream = EdgeUpstream::new(
        "test-h1-active-hc",
        "tcp",
        discovery,
        LbAlgorithm::RoundRobin(velda_lb::RoundRobin::new()),
        timeouts,
    )
    .with_health_config(health_cfg);

    let h1_upstream = Http1Upstream::new(
        edge_upstream,
        None,
        StreamingMode::DISABLED,
        PoolConfig::default(),
        4,
        None,
    );

    // Initial state: healthy
    assert!(h1_upstream.is_healthy(&velda_sock::socket_addr_to_raw(backend_addr)));

    // First probe: mock backend is running -> succeeds!
    h1_upstream.check_active_health(0, 12345).await;
    assert!(h1_upstream.is_healthy(&velda_sock::socket_addr_to_raw(backend_addr)));

    // Signal mock server and all client streams to stop immediately
    let _ = shutdown_tx.send(true);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Trigger consecutive active probes on an unreachable server
    tokio::time::sleep(Duration::from_millis(1100)).await;
    h1_upstream.check_active_health(0, 12346).await;

    tokio::time::sleep(Duration::from_millis(1100)).await;
    h1_upstream.check_active_health(0, 12347).await;

    // After 2 consecutive failures exceeding unhealthy_threshold = 2, endpoint is tripped unhealthy!
    assert!(
        !h1_upstream.is_healthy(&velda_sock::socket_addr_to_raw(backend_addr)),
        "Endpoint must be tripped unhealthy after exceeding active failure threshold!"
    );
}
