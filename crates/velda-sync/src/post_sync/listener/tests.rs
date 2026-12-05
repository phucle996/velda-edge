use super::*;
use tempfile::tempdir;

fn cfg(id: &str, addr: &str, transport_proto: &str, app_proto: &str) -> ListenerConfig {
    ListenerConfig {
        id: id.into(),
        address: addr.into(),
        transport: ListenerTransportConfig {
            protocol: transport_proto.into(),
        },
        application: ListenerApplicationConfig {
            protocol: app_proto.into(),
            version: None,
            streaming: velda_core::StreamingMode::DISABLED,
        },
        tls: Default::default(),
        http1: None,
        http2: None,
        grpc: None,
        http3: None,
        raw: None,
        telemetry_sampling: (app_proto != "raw")
            .then_some(ListenerTelemetrySamplingConfig { rate: 1.0 }),
    }
}

#[test]
fn parse_and_validate() {
    let json = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "http",
            "address": " 0.0.0.0:80 ",
            "transport": { "protocol": "TCP" },
            "application": { "protocol": "HTTP1", "version": "1.1", "streaming": [] },
            "tls": { "enabled": false },
            "telemetry_sampling": { "rate": 1.0 },
            "http1": { "max_body_size": 10485760, "max_header_size": 65536, "idle_timeout_ms": 30000 }
        }]
    }"#;

    let mut listeners = parse_listeners(json.as_bytes()).unwrap();
    validate_listeners(&mut listeners).unwrap();
    assert_eq!(listeners[0].address, "0.0.0.0:80");
    assert_eq!(listeners[0].transport.protocol, "tcp");
    assert_eq!(listeners[0].application.protocol, "http1");
    assert_eq!(listeners[0].application.version.as_deref(), Some("1.1"));
    assert_eq!(
        listeners[0].http1.as_ref().unwrap().max_header_size,
        Some(65536)
    );

    let omitted_block = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "http",
            "address": "0.0.0.0:80",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http1", "streaming": [] },
            "tls": { "enabled": false },
            "telemetry_sampling": { "rate": 1.0 }
        }]
    }"#;
    let mut listeners = parse_listeners(omitted_block.as_bytes()).unwrap();
    validate_listeners(&mut listeners).unwrap();
    assert!(listeners[0].http1.is_none());
}

#[test]
fn reject_invalid_listeners() {
    let missing_streaming = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "http",
            "address": "0.0.0.0:80",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http1" },
            "tls": { "enabled": false }
        }]
    }"#;
    assert!(parse_listeners(missing_streaming.as_bytes()).is_err());

    let conflicting = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "http",
            "address": "0.0.0.0:80",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http1", "streaming": [] },
            "tls": { "enabled": false },
            "telemetry_sampling": { "rate": 1.0 },
            "http2": { "max_concurrent_streams": 256 }
        }]
    }"#;
    let mut listeners = parse_listeners(conflicting.as_bytes()).unwrap();
    assert!(validate_listeners(&mut listeners).is_err());

    assert!(matches!(
        validate_listeners(&mut [cfg(
            "bad-transport",
            "0.0.0.0:80",
            "unsupported_proto",
            "http1"
        )]),
        Err(SyncError::Validation { .. })
    ));
    assert!(matches!(
        validate_listeners(&mut [cfg("bad-app", "0.0.0.0:80", "tcp", "unsupported_app")]),
        Err(SyncError::Validation { .. })
    ));
    assert!(matches!(
        validate_listeners(&mut [
            cfg("http", "0.0.0.0:80", "tcp", "http1"),
            cfg("http", "0.0.0.0:8080", "tcp", "http1"),
        ]),
        Err(SyncError::Validation { .. })
    ));
}

#[test]
fn port_conflicts() {
    let err = validate_listeners(&mut [
        cfg("http-1", "127.0.0.1:18080", "tcp", "http1"),
        cfg("tcp-1", "127.0.0.1:18080", "tcp", "raw"),
    ])
    .unwrap_err();
    assert!(err.to_string().contains("Internal port conflict"));

    let err = validate_listeners(&mut [
        cfg("all", "0.0.0.0:18081", "tcp", "http1"),
        cfg("loopback", "127.0.0.1:18081", "tcp", "raw"),
    ])
    .unwrap_err();
    assert!(err.to_string().contains("Internal port conflict"));

    assert!(
        validate_listeners(&mut [
            cfg("dns-tcp", "127.0.0.1:18082", "tcp", "raw"),
            cfg("dns-udp", "127.0.0.1:18082", "udp", "raw"),
        ])
        .is_ok()
    );

    let host_socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host_socket.local_addr().unwrap().port();
    let mut listeners = vec![cfg(
        "host-conflict",
        &format!("127.0.0.1:{port}"),
        "tcp",
        "raw",
    )];
    assert!(
        validate_listeners(&mut listeners)
            .unwrap_err()
            .to_string()
            .contains("Host OS port conflict")
    );
    drop(host_socket);
    assert!(validate_listeners(&mut listeners).is_ok());
}

#[test]
fn binary_roundtrip() {
    let tmp = tempdir().unwrap();
    let listeners = vec![cfg("http", "0.0.0.0:80", "tcp", "http1")];
    let mut binary = compile_listeners_to_binary(&listeners, 5, [0x11u8; 32]).unwrap();

    let (header, restored) = unpack_listeners_from_binary(&binary).unwrap();
    assert_eq!(header.revision, 5);
    assert_eq!(header.compiler_version, schema::CURRENT_COMPILER_VERSION);
    assert_eq!(restored, listeners);

    persist_listeners(tmp.path(), b"{\"listeners\": []}", &binary).unwrap();
    assert!(tmp.path().join("config/listeners.json").exists());
    assert!(tmp.path().join("runtime/listeners.bin").exists());

    binary[8..12].copy_from_slice(&1u32.to_le_bytes());
    assert!(
        unpack_listeners_from_binary(&binary)
            .unwrap_err()
            .to_string()
            .contains("Compiler version mismatch")
    );
}

#[test]
fn streaming_and_http_family() {
    let mut invalid_raw = vec![cfg("raw-stream", "127.0.0.1:18090", "tcp", "raw")];
    invalid_raw[0].application.streaming = velda_core::StreamingMode::SERVER;
    assert!(
        validate_listeners(&mut invalid_raw)
            .unwrap_err()
            .to_string()
            .contains("does not support L7 streaming")
    );

    let mut valid_h2 = vec![cfg("h2-stream", "127.0.0.1:18091", "tcp", "http2")];
    valid_h2[0].application.streaming = velda_core::StreamingMode::SERVER;
    assert!(validate_listeners(&mut valid_h2).is_ok());

    let http_family = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "web-in",
            "address": "127.0.0.1:61443",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http", "streaming": ["server"] },
            "tls": { "enabled": true },
            "telemetry_sampling": { "rate": 1.0 },
            "http1": { "max_body_size": 10485760, "max_header_size": 65536 },
            "http2": { "max_body_size": 10485760, "max_concurrent_streams": 256 }
        }]
    }"#;
    let mut listeners = parse_listeners(http_family.as_bytes()).unwrap();
    validate_listeners(&mut listeners).unwrap();
    assert_eq!(listeners[0].application.protocol, "http");
    assert!(listeners[0].http1.is_some() && listeners[0].http2.is_some());

    let bad_http_family = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "web-bad",
            "address": "127.0.0.1:61443",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http", "streaming": [] },
            "tls": { "enabled": true },
            "grpc": { "max_message_size": 8388608 }
        }]
    }"#;
    let mut bad = parse_listeners(bad_http_family.as_bytes()).unwrap();
    assert!(
        validate_listeners(&mut bad)
            .unwrap_err()
            .to_string()
            .contains("conflicting protocol blocks")
    );
}

#[test]
fn parse_example_listeners() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("example/listeners.json");
    let content = std::fs::read(&path).unwrap();
    let mut listeners = parse_listeners(&content).unwrap();
    assert_eq!(listeners.len(), 5);
    validate_listeners(&mut listeners).unwrap();
    let protos: Vec<&str> = listeners
        .iter()
        .map(|l| l.application.protocol.as_str())
        .collect();
    assert_eq!(protos, ["http", "http", "grpc", "http", "raw"]);
}

#[test]
fn alt_svc_validation() {
    let json = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "web-altsvc",
            "address": "127.0.0.1:61445",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http", "streaming": [] },
            "tls": { "enabled": true },
            "telemetry_sampling": { "rate": 1.0 },
            "http1": { "alt_svc": { "port": 8443, "max_age": 3600, "persist": true } },
            "http2": { "alt_svc": { "port": 443 } }
        }]
    }"#;
    let mut listeners = parse_listeners(json.as_bytes()).unwrap();
    validate_listeners(&mut listeners).unwrap();

    let h1_alt = listeners[0]
        .http1
        .as_ref()
        .unwrap()
        .effective_alt_svc()
        .unwrap();
    assert_eq!(
        h1_alt.to_header_value_string(),
        "h3=\":8443\"; ma=3600; persist=1"
    );

    let h2_alt = listeners[0]
        .http2
        .as_ref()
        .unwrap()
        .effective_alt_svc()
        .unwrap();
    assert_eq!(h2_alt.to_header_value_string(), "h3=\":443\"; ma=86400");

    let bad_port = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "bad-port",
            "address": "127.0.0.1:61446",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http", "streaming": [] },
            "tls": { "enabled": true },
            "http1": { "alt_svc": { "port": 0 } }
        }]
    }"#;
    assert!(
        validate_listeners(&mut parse_listeners(bad_port.as_bytes()).unwrap())
            .unwrap_err()
            .to_string()
            .contains("invalid alt_svc port 0")
    );

    let bad_ma = r#"{
        "schema_version": 1,
        "listeners": [{
            "id": "bad-ma",
            "address": "127.0.0.1:61447",
            "transport": { "protocol": "tcp" },
            "application": { "protocol": "http", "streaming": [] },
            "tls": { "enabled": true },
            "http2": { "alt_svc": { "port": 443, "max_age": 0 } }
        }]
    }"#;
    assert!(
        validate_listeners(&mut parse_listeners(bad_ma.as_bytes()).unwrap())
            .unwrap_err()
            .to_string()
            .contains("invalid alt_svc max_age 0")
    );
}

#[test]
fn telemetry_sampling() {
    let json = r#"{
        "schema_version": 1,
        "listeners": [
            {
                "id": "web-sampled",
                "address": "127.0.0.1:61448",
                "transport": { "protocol": "tcp" },
                "application": { "protocol": "http", "streaming": [] },
                "tls": { "enabled": false },
                "telemetry_sampling": { "rate": 0.01 }
            },
            {
                "id": "grpc-sampled",
                "address": "127.0.0.1:61449",
                "transport": { "protocol": "tcp" },
                "application": { "protocol": "grpc", "streaming": [] },
                "tls": { "enabled": false },
                "telemetry_sampling": { "rate": 0.25 }
            }
        ]
    }"#;
    let mut listeners = parse_listeners(json.as_bytes()).unwrap();
    validate_listeners(&mut listeners).unwrap();
    let bin = compile_listeners_to_binary(&listeners, 9, [0x22u8; 32]).unwrap();
    let (_, restored) = unpack_listeners_from_binary(&bin).unwrap();
    assert_eq!(restored, listeners);

    for (raw, expected_err) in [
        (
            r#"{ "schema_version": 1, "listeners": [{ "id": "bad-rate", "address": "127.0.0.1:61450", "transport": { "protocol": "tcp" }, "application": { "protocol": "http1", "streaming": [] }, "tls": { "enabled": false }, "telemetry_sampling": { "rate": 1.5 } }] }"#,
            "rate",
        ),
        (
            r#"{ "schema_version": 1, "listeners": [{ "id": "missing", "address": "127.0.0.1:61451", "transport": { "protocol": "tcp" }, "application": { "protocol": "http", "streaming": [] }, "tls": { "enabled": false } }] }"#,
            "must explicitly declare 'telemetry_sampling'",
        ),
        (
            r#"{ "schema_version": 1, "listeners": [{ "id": "raw-bad", "address": "127.0.0.1:61452", "transport": { "protocol": "tcp" }, "application": { "protocol": "raw", "streaming": [] }, "tls": { "enabled": false }, "telemetry_sampling": { "rate": 0.1 } }] }"#,
            "does not support telemetry_sampling",
        ),
    ] {
        let mut ls = parse_listeners(raw.as_bytes()).unwrap();
        assert!(
            validate_listeners(&mut ls)
                .unwrap_err()
                .to_string()
                .contains(expected_err)
        );
    }

    let unknown_key = r#"{ "schema_version": 1, "listeners": [{ "id": "uk", "address": "127.0.0.1:61453", "transport": { "protocol": "tcp" }, "application": { "protocol": "http", "streaming": [] }, "tls": { "enabled": false }, "telemetry_sampling": { "rate": 0.1, "extra": true } }] }"#;
    assert!(parse_listeners(unknown_key.as_bytes()).is_err());
}
