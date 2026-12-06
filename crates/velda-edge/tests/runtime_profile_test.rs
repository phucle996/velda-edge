use std::fs;

use velda_core::hardware::HardwareTopology;
use velda_edge::{RuntimeProfile, resolve_runtime_profile};

#[test]
fn hardware_scaling() {
    const MB: usize = 1024 * 1024;
    const GB: usize = 1024 * MB;

    for (ram_bytes, cores) in [
        (256 * MB, 1),
        (1024 * MB, 2),
        (4 * GB, 3),
        (16 * GB, 6),
        (48 * GB, 16),
        (256 * GB, 64),
    ] {
        let hardware = HardwareTopology::with_workers_and_memory(cores, ram_bytes);
        let profile = RuntimeProfile::from_hardware(&hardware);

        let expected_tcp_max_conns = (hardware.memory_bytes / 32768).clamp(10_000, 2_000_000);
        let expected_dns_cap = (hardware.memory_bytes / (1024 * 1024)).clamp(256, 16384);
        let expected_tls_cap = ((hardware.memory_bytes / (1024 * 1024)) * 2).clamp(1024, 65536);
        let expected_early_data = if hardware.memory_bytes >= 2 * GB {
            16 * 1024
        } else {
            0
        };

        assert_eq!(profile.transport.io_workers, cores);
        assert_eq!(profile.transport.tcp.concurrency_shards, cores);
        assert_eq!(profile.to_udp_socket_config().concurrency_shards, cores);
        assert_eq!(
            profile.transport.max_active_connections,
            expected_tcp_max_conns
        );
        assert_eq!(profile.discovery.max_dns_cache_capacity, expected_dns_cap);
        assert!(profile.discovery.max_lkg_capacity <= profile.discovery.max_dns_cache_capacity);
        assert_eq!(profile.tls.session_cache_capacity, expected_tls_cap);
        assert_eq!(profile.tls.max_early_data_size, expected_early_data);
        assert_eq!(
            profile.to_tls_server_params().session_cache_capacity,
            expected_tls_cap
        );
        assert_eq!(
            profile.to_dns_resolver_config().cache_capacity,
            expected_dns_cap
        );
        assert!(profile.to_tcp_listener_config().backlog >= 1024);
        assert_eq!(
            profile.overload,
            velda_core::hardware::OverloadConfig::from_memory_bytes(hardware.memory_bytes())
        );
    }
}

#[test]
fn resolve_default_writeback() {
    let temp_dir = tempfile::tempdir().unwrap();
    let runtime_json_path = temp_dir.path().join("runtime.json");
    assert!(!runtime_json_path.exists());

    let hardware = HardwareTopology::with_workers_and_memory(2, 160 * 1024 * 1024 * 1024);
    let resolved = resolve_runtime_profile(temp_dir.path(), &hardware);
    assert_eq!(resolved.transport.io_workers, 2);

    let content = fs::read_to_string(&runtime_json_path).unwrap();
    assert!(!content.contains("\"hardware\""));
    assert!(!content.contains("\"io_workers\""));
    let parsed: RuntimeProfile = serde_json::from_str(&content).unwrap();
    let expected_dns_cap = (hardware.memory_bytes / (1024 * 1024)).clamp(256, 16384);
    assert_eq!(parsed.discovery.max_dns_cache_capacity, expected_dns_cap);
}

#[test]
fn resolve_overrides() {
    let temp_dir = tempfile::tempdir().unwrap();
    let runtime_json_path = temp_dir.path().join("runtime.json");

    let json = r#"{
        "version": 1,
        "hardware": {
            "detected_cores": 64,
            "worker_threads": 64
        },
        "discovery": {
            "max_dns_cache_capacity": 99999
        },
        "transport": {
            "io_workers": 64,
            "max_active_connections": 750000,
            "tcp": {
                "backlog": 9999,
                "copy_buffer_size": 49152
            },
            "udp": {
                "recv_buffer_size": 5242880
            }
        },
        "tls": {
            "session_cache_capacity": 50000,
            "session_shards": 64,
            "max_early_data_size": 65536,
            "send_tls13_tickets": 7,
            "handshake_timeout_secs": 12
        },
        "overload": {
            "shedding_high_watermark": 0.85,
            "shedding_low_watermark": 0.75,
            "critical_high_watermark": 0.95,
            "critical_low_watermark": 0.88
        }
    }"#;

    fs::write(&runtime_json_path, json).unwrap();
    let hardware = HardwareTopology::with_workers_and_memory(4, 4 * 1024 * 1024 * 1024);
    let resolved = resolve_runtime_profile(temp_dir.path(), &hardware);

    assert_eq!(resolved.hardware.detected_ram_bytes, 4 * 1024 * 1024 * 1024);
    assert_eq!(resolved.hardware.detected_cores, 4);
    assert_eq!(resolved.transport.io_workers, 4);
    assert_eq!(resolved.discovery.max_dns_cache_capacity, 99_999);
    assert_eq!(resolved.discovery.max_negative_ttl_secs, 60);
    assert_eq!(resolved.transport.max_active_connections, 750_000);
    assert_eq!(resolved.transport.tcp.backlog, 9999);
    assert_eq!(resolved.transport.tcp.copy_buffer_size, 49_152);
    assert_eq!(resolved.transport.udp.recv_buffer_size, Some(5_242_880));

    let tls_params = resolved.to_tls_server_params();
    assert_eq!(tls_params.session_cache_capacity, 50_000);
    assert_eq!(tls_params.session_shards, 64);
    assert_eq!(tls_params.max_early_data_size, 65_536);
    assert_eq!(tls_params.send_tls13_tickets, 7);
    assert_eq!(tls_params.handshake_timeout.as_secs(), 12);

    assert_eq!(resolved.overload.shedding_high_watermark, 0.85);
    assert_eq!(resolved.overload.critical_high_watermark, 0.95);

    let updated: RuntimeProfile =
        serde_json::from_str(&fs::read_to_string(&runtime_json_path).unwrap()).unwrap();
    assert_eq!(updated.discovery.max_dns_cache_capacity, 99_999);
    assert_eq!(updated.transport.max_active_connections, 750_000);
}

#[test]
fn parse_example_json() {
    let example_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../velda-sync/example/runtime.json");
    let content = fs::read_to_string(&example_path).unwrap();
    assert!(!content.contains("\"hardware\""));
    assert!(!content.contains("\"io_workers\""));

    let profile: RuntimeProfile = serde_json::from_str(&content).unwrap();
    assert_eq!(profile.version, 1);
    assert_eq!(profile.tls.session_cache_capacity, 8192);
    assert_eq!(profile.tls.send_tls13_tickets, 4);
}
