use std::fs;
use std::time::Duration;
use tempfile::tempdir;
use tokio::sync::watch;

use velda_edge::{EdgeConfig, EdgeSupervisor};

#[tokio::test]
async fn bootstrap_shutdown() {
    let tmp = tempdir().unwrap();
    let storage_dir = tmp.path().join("storage");
    let socket_path = tmp.path().join("edge_bootstrap.sock");
    let runtime_dir = storage_dir.join("runtime");

    assert!(!runtime_dir.exists());

    let config = EdgeConfig::new(&storage_dir, &socket_path);
    let supervisor =
        EdgeSupervisor::bootstrap(config).expect("Bootstrap must succeed on unconfigured node");

    let runtime_json_path = runtime_dir.join("runtime.json");
    assert!(
        runtime_json_path.exists(),
        "runtime.json must be generated on first boot"
    );

    let profile = &supervisor.runtime_profile;
    assert!(profile.discovery.max_dns_cache_capacity >= 1_000);
    assert!(profile.discovery.max_lkg_capacity >= 500);
    assert!(profile.transport.io_workers >= 1);

    assert_eq!(supervisor.shared_runtime.load().revision, 0);
    assert_eq!(supervisor.shared_runtime.load().config.listeners.len(), 0);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let supervisor_task = tokio::spawn(async move { supervisor.run(shutdown_rx).await });

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(socket_path.exists());

    shutdown_tx.send(true).unwrap();
    let res = supervisor_task.await.unwrap();
    assert!(res.is_ok());
}

#[tokio::test]
async fn bootstrap_metrics_exporter() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use velda_sync::compile_plugins_to_binary;
    use velda_sync::post_sync::plugin::PluginConfig;

    let tmp = tempdir().unwrap();
    let storage_dir = tmp.path().join("storage");
    let socket_path = tmp.path().join("edge_prom.sock");
    let runtime_dir = storage_dir.join("runtime");
    fs::create_dir_all(&runtime_dir).unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let prom_port = listener.local_addr().unwrap().port();
    drop(listener);
    let prom_addr = format!("127.0.0.1:{prom_port}");

    let exporter_plugin = PluginConfig {
        id: "metrics_exporter".into(),
        kind: "metrics_exporter".into(),
        config: serde_json::json!({
            "targets": [
                {
                    "mode": "pull",
                    "listen": prom_addr,
                    "path": "/metrics",
                    "protocol": "http",
                    "scrape": {
                        "timeout_ms": 5000,
                        "max_concurrency": 8,
                        "max_buffer_size_kb": 256
                    },
                    "tls": { "mode": "none" },
                    "cors": { "enabled": false, "allow_origins": [], "allow_methods": [], "allow_headers": [] },
                    "auth": { "mode": "none" }
                }
            ]
        }),
    };
    let bin = compile_plugins_to_binary(&[exporter_plugin], 1, [0x42u8; 32]).unwrap();
    fs::write(runtime_dir.join("plugins.bin"), bin).unwrap();

    let config = EdgeConfig::new(&storage_dir, &socket_path);
    let supervisor =
        EdgeSupervisor::bootstrap(config).expect("Bootstrap with plugins must succeed");

    assert_eq!(supervisor.shared_runtime.load().config.plugins.len(), 1);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let supervisor_task = tokio::spawn(async move { supervisor.run(shutdown_rx).await });

    tokio::time::sleep(Duration::from_millis(100)).await;

    {
        let mut stream = TcpStream::connect(&prom_addr).await.unwrap();
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();

        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.ends_with("OK"));
    }

    {
        let mut stream = TcpStream::connect(&prom_addr).await.unwrap();
        stream
            .write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();

        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("velda_requests_total"));
        assert!(resp.contains("velda_connections_total"));
    }

    shutdown_tx.send(true).unwrap();
    let res = supervisor_task.await.unwrap();
    assert!(res.is_ok());
}

#[test]
fn lkg_json_fallback() {
    let tmp = tempdir().unwrap();
    let storage_dir = tmp.path();
    let runtime_dir = storage_dir.join("runtime");
    let config_dir = storage_dir.join("config");
    fs::create_dir_all(&runtime_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();

    let json = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "web-lkg",
            "address": "127.0.0.1:61555",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http1", "streaming": [] },
            "tls": { "enabled": false },
            "telemetry_sampling": { "rate": 0.01 }
        }]
    }"#;
    fs::write(config_dir.join("listeners.json"), json).unwrap();

    let listeners = velda_sync::post_sync::listener::parse_listeners(json.as_bytes()).unwrap();
    let mut bin =
        velda_sync::post_sync::listener::compile_listeners_to_binary(&listeners, 1, [0u8; 32])
            .unwrap();
    bin[8..12].copy_from_slice(&1u32.to_le_bytes());
    fs::write(runtime_dir.join("listeners.bin"), &bin).unwrap();

    let loaded = velda_edge::app::config::load_listeners(&runtime_dir)
        .expect("Must recover from config/listeners.json when binary compiler_version mismatches");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, "web-lkg");
    assert_eq!(loaded[0].telemetry_sampling.unwrap().rate, 0.01);
}
