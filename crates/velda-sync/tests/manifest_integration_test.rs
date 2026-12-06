mod common;

use std::fs;
use tempfile::tempdir;
use velda_sync::post_sync::{listener, plugin, route, tls, upstream};
use velda_sync::provider::{LocalFileProvider, Provider};
use velda_sync::{SyncComposition, SyncOutcome};

#[tokio::test]
async fn manifest_sync_roundtrip() {
    let dir = common::example_dir();
    assert!(dir.exists(), "Example directory must exist at {:?}", dir);

    let storage_dir = tempdir().unwrap();
    let socket_path = storage_dir.path().join("edge_test.sock");

    let provider = Provider::LocalFile(LocalFileProvider::new(&dir));
    let mut composition = SyncComposition::new(provider, storage_dir.path(), &socket_path);

    let outcome = composition
        .reconcile()
        .await
        .expect("Initial reconciliation must succeed");

    let expected_domains = vec![
        "listeners".to_string(),
        "upstreams".to_string(),
        "tls".to_string(),
        "etp".to_string(),
        "routes".to_string(),
        "plugins".to_string(),
    ];

    match outcome {
        SyncOutcome::Updated { changed_domains } => {
            assert_eq!(changed_domains, expected_domains);
        }
        SyncOutcome::Unchanged => panic!("First sync must publish updates"),
    }

    let manifest_lkg = storage_dir.path().join("config/manifest.json");
    assert!(
        manifest_lkg.exists(),
        "manifest.json must be persisted to LKG"
    );

    let routes_bin = storage_dir.path().join("runtime/routes.bin");
    assert!(routes_bin.exists());
    let routes_bytes = fs::read(&routes_bin).unwrap();
    let (r_header, r_list) = route::unpack_routes_from_binary(&routes_bytes).unwrap();
    assert_eq!(r_header.revision, 42);
    assert_eq!(r_list.len(), 5);

    let upstreams_bin = storage_dir.path().join("runtime/upstreams.bin");
    assert!(upstreams_bin.exists());
    let upstreams_bytes = fs::read(&upstreams_bin).unwrap();
    let (u_header, u_list) = upstream::unpack_upstreams_from_binary(&upstreams_bytes).unwrap();
    assert_eq!(u_header.revision, 42);
    assert_eq!(u_list.len(), 6);

    let listeners_bin = storage_dir.path().join("runtime/listeners.bin");
    assert!(listeners_bin.exists());
    let listeners_bytes = fs::read(&listeners_bin).unwrap();
    let (l_header, l_list) = listener::unpack_listeners_from_binary(&listeners_bytes).unwrap();
    assert_eq!(l_header.revision, 42);
    assert_eq!(l_list.len(), 5);

    let plugins_bin = storage_dir.path().join("runtime/plugins.bin");
    assert!(plugins_bin.exists());
    let plugins_bytes = fs::read(&plugins_bin).unwrap();
    let (p_header, p_list) = plugin::unpack_plugins_from_binary(&plugins_bytes).unwrap();
    assert_eq!(p_header.revision, 42);
    assert_eq!(p_list.len(), 12);

    let tls_bin = storage_dir.path().join("runtime/tls.bin");
    assert!(tls_bin.exists());
    let tls_bytes = fs::read(&tls_bin).unwrap();
    let (t_header, t_file) = tls::unpack_tls_from_binary(&tls_bytes).unwrap();
    assert_eq!(t_header.revision, 42);
    assert_eq!(t_file.len(), 2);

    let second_run = composition
        .reconcile()
        .await
        .expect("Second reconciliation must succeed");
    assert_eq!(
        second_run,
        SyncOutcome::Unchanged,
        "Subsequent reconciliation without changes must be Unchanged"
    );
}

#[tokio::test]
async fn etp_mismatch_rejected() {
    let example_dir = common::example_dir();
    let cfg_dir = tempdir().unwrap();
    for name in [
        "manifest.json",
        "listeners.json",
        "upstreams.json",
        "routes.json",
        "tls.json",
        "etp.json",
    ] {
        fs::copy(example_dir.join(name), cfg_dir.path().join(name)).unwrap();
    }

    let mut etp_val: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(cfg_dir.path().join("etp.json")).unwrap())
            .unwrap();
    etp_val["etps"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "redis-wrong",
            "kind": "redis",
            "security": "plain",
            "pool": { "pool_size": 2, "connect_timeout_ms": 2000, "idle_timeout_ms": 60000 },
            "settings": { "host": "127.0.0.1", "port": 6379 }
        }));
    fs::write(
        cfg_dir.path().join("etp.json"),
        serde_json::to_vec_pretty(&etp_val).unwrap(),
    )
    .unwrap();

    let mut plugins_val: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(example_dir.join("plugins.json")).unwrap())
            .unwrap();
    for p in plugins_val["plugins"].as_array_mut().unwrap() {
        if p["id"] == "oauth2_introspection" {
            p["config"]["etp_id"] = serde_json::json!("redis-wrong");
        }
    }
    fs::write(
        cfg_dir.path().join("plugins.json"),
        serde_json::to_vec_pretty(&plugins_val).unwrap(),
    )
    .unwrap();

    let storage_dir = tempdir().unwrap();
    let socket_path = storage_dir.path().join("edge_err.sock");
    let provider = Provider::LocalFile(LocalFileProvider::new(cfg_dir.path()));
    let mut composition = SyncComposition::new(provider, storage_dir.path(), &socket_path);

    let err = composition.reconcile().await.unwrap_err();
    assert!(
        err.to_string().contains("has kind 'redis'"),
        "expected mismatched ETP kind rejection, got: {err}"
    );
    assert!(
        !storage_dir.path().join("runtime/plugins.bin").exists(),
        "plugins.bin must not be persisted when ETP kind check fails"
    );
}

#[tokio::test]
async fn plugin_instance_and_canary_upstream() {
    let example_dir = common::example_dir();
    let cfg_dir = tempdir().unwrap();
    for name in [
        "manifest.json",
        "listeners.json",
        "upstreams.json",
        "tls.json",
        "etp.json",
    ] {
        fs::copy(example_dir.join(name), cfg_dir.path().join(name)).unwrap();
    }

    let plugins_json = serde_json::json!({
        "schema_version": 1,
        "plugins": [
            {
                "id": "ip-orders",
                "kind": "ip_filter",
                "config": {
                    "mode": "allow",
                    "allow_cidrs": ["10.0.0.0/8"],
                    "deny_cidrs": [],
                    "client_ip_source": "x_forwarded_for"
                }
            },
            {
                "id": "canary-orders",
                "kind": "canary",
                "config": {
                    "canary_upstream": "events",
                    "ratio": 250,
                    "rules": [{ "name": "x-canary", "value": "v2" }],
                    "hash_headers": ["x-user-id"]
                }
            },
            {
                "id": "cors-orders",
                "kind": "cors",
                "config": {
                    "allow_origins": ["https://app.velda.io"],
                    "expose_headers": ["x-request-id"],
                    "allow_credentials": false
                }
            }
        ]
    });
    fs::write(
        cfg_dir.path().join("plugins.json"),
        serde_json::to_vec_pretty(&plugins_json).unwrap(),
    )
    .unwrap();

    let routes_json = serde_json::json!({
        "schema_version": 1,
        "routes": [
            {
                "id": "api-orders",
                "kind": "l7",
                "listener": "web-in",
                "match": { "path_prefix": "/orders" },
                "upstream": "users",
                "plugins": {
                    "pre_route": ["ip-orders"],
                    "pre_upstream": ["canary-orders"],
                    "post_response": ["cors-orders"]
                }
            }
        ]
    });
    fs::write(
        cfg_dir.path().join("routes.json"),
        serde_json::to_vec_pretty(&routes_json).unwrap(),
    )
    .unwrap();

    let storage_dir = tempdir().unwrap();
    let socket_path = storage_dir.path().join("edge_multi.sock");
    let provider = Provider::LocalFile(LocalFileProvider::new(cfg_dir.path()));
    let mut composition = SyncComposition::new(provider, storage_dir.path(), &socket_path);
    assert!(matches!(
        composition.reconcile().await.unwrap(),
        SyncOutcome::Updated { .. }
    ));

    let mut bad_plugins = plugins_json;
    bad_plugins["plugins"][1]["config"]["canary_upstream"] = serde_json::json!("missing-v2");
    fs::write(
        cfg_dir.path().join("plugins.json"),
        serde_json::to_vec_pretty(&bad_plugins).unwrap(),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(cfg_dir.path().join("manifest.json")).unwrap())
            .unwrap();
    manifest["revision"] = serde_json::json!(43);
    fs::write(
        cfg_dir.path().join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let err = composition.reconcile().await.unwrap_err();
    assert!(
        err.to_string().contains("does not exist in upstreams"),
        "expected missing canary_upstream rejection, got: {err}"
    );
}
