mod common;

use std::fs;
use tempfile::tempdir;
use velda_sync::SyncOutcome;
use velda_sync::domain::route;

#[tokio::test]
async fn noop_identical_checksum() {
    let dir = common::example_dir();
    let (mut comp, _storage) = common::make_composition(&dir);

    let r1 = comp.reconcile().await.unwrap();
    assert!(matches!(r1, SyncOutcome::Updated { .. }));

    let r2 = comp.reconcile().await.unwrap();
    assert_eq!(r2, SyncOutcome::Unchanged);

    let r3 = comp.reconcile().await.unwrap();
    assert_eq!(r3, SyncOutcome::Unchanged);
}

#[tokio::test]
async fn rollback_rejected() {
    let tmp = tempdir().unwrap();

    common::write_manifest(tmp.path(), 10, &[("routes", "routes.json", true)]);
    fs::write(
        tmp.path().join("routes.json"),
        r#"{ "schema_version": 1, "routes": [{ "id": "r1", "kind": "l7", "listener": "http", "match": { "path_prefix": "/" }, "upstream": "us1" }] }"#,
    )
    .unwrap();

    let (mut comp, _storage) = common::make_composition(tmp.path());
    let r1 = comp.reconcile().await.unwrap();
    assert!(matches!(r1, SyncOutcome::Updated { .. }));

    common::write_manifest(tmp.path(), 5, &[("routes", "routes.json", true)]);
    fs::write(
        tmp.path().join("routes.json"),
        r#"{ "schema_version": 1, "routes": [{ "id": "r2", "kind": "l7", "listener": "http", "match": { "path_prefix": "/new" }, "upstream": "us2" }] }"#,
    )
    .unwrap();

    let r2 = comp.reconcile().await.unwrap();
    assert_eq!(
        r2,
        SyncOutcome::Unchanged,
        "Rollback to lower revision with different content must be rejected"
    );
}

#[tokio::test]
async fn duplicate_domain_first_wins() {
    let tmp = tempdir().unwrap();
    let manifest = r#"{
        "schema_version": 1,
        "revision": 1,
        "configuration": {
            "files": [
                { "name": "routes", "path": "routes_v1.json", "required": true },
                { "name": "routes", "path": "routes_v2.json", "required": true }
            ]
        }
    }"#;
    fs::write(tmp.path().join("manifest.json"), manifest).unwrap();
    fs::write(
        tmp.path().join("routes_v1.json"),
        r#"{ "schema_version": 1, "routes": [{ "id": "old", "kind": "l7", "listener": "http", "match": { "path_prefix": "/old" }, "upstream": "us1" }] }"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("routes_v2.json"),
        r#"{ "schema_version": 1, "routes": [{ "id": "new", "kind": "l7", "listener": "http", "match": { "path_prefix": "/new" }, "upstream": "us2" }] }"#,
    )
    .unwrap();

    let (mut comp, storage) = common::make_composition(tmp.path());
    let res = comp.reconcile().await;
    assert!(
        res.is_ok(),
        "Duplicate domain entries must not block: {:?}",
        res.err()
    );

    let bin = fs::read(storage.path().join("runtime/routes.bin")).unwrap();
    let (_header, list) = route::unpack_routes_from_binary(&bin).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].id, "old",
        "First entry wins when revisions are equal"
    );
}

#[tokio::test]
async fn rapid_revisions() {
    let tmp = tempdir().unwrap();

    for rev in 1..=10u64 {
        common::write_manifest(tmp.path(), rev, &[("routes", "routes.json", true)]);
        let routes: Vec<String> = (0..rev)
            .map(|i| {
                format!(
                    r#"{{ "id": "r{rev}-{i}", "kind": "l7", "listener": "http", "match": {{ "path_prefix": "/v{rev}/{i}" }}, "upstream": "us{i}" }}"#
                )
            })
            .collect();
        fs::write(
            tmp.path().join("routes.json"),
            format!(
                r#"{{ "schema_version": 1, "routes": [{}] }}"#,
                routes.join(",")
            ),
        )
        .unwrap();
    }

    let (mut comp, storage) = common::make_composition(tmp.path());
    let res = comp.reconcile().await.unwrap();
    assert!(matches!(res, SyncOutcome::Updated { .. }));

    let bin = fs::read(storage.path().join("runtime/routes.bin")).unwrap();
    let (header, list) = route::unpack_routes_from_binary(&bin).unwrap();
    assert_eq!(header.revision, 10, "Must reflect latest revision");
    assert_eq!(list.len(), 10, "Must contain routes from rev 10");
}

#[tokio::test]
async fn atomic_reject_no_partial_lkg() {
    let example_dir = common::example_dir();
    let tmp = tempdir().unwrap();
    for name in [
        "manifest.json",
        "listeners.json",
        "upstreams.json",
        "tls.json",
        "etp.json",
    ] {
        fs::copy(example_dir.join(name), tmp.path().join(name)).unwrap();
    }
    fs::write(
        tmp.path().join("routes.json"),
        r#"{ "schema_version": 1, "routes": [{ "id": "bad", "kind": "l7", "listener": "missing-listener", "match": { "path_prefix": "/" }, "upstream": "missing" }] }"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("plugins.json"),
        r#"{ "schema_version": 1, "plugins": [] }"#,
    )
    .unwrap();

    let (mut comp, storage) = common::make_composition(tmp.path());
    assert!(comp.reconcile().await.is_err());
    assert!(!storage.path().join("runtime/listeners.bin").exists());
    assert!(!storage.path().join("runtime/upstreams.bin").exists());
    assert!(!storage.path().join("runtime/routes.bin").exists());
}

#[tokio::test]
async fn hydrate_lkg_on_restart() {
    let dir = common::example_dir();
    let (mut comp1, storage) = common::make_composition(&dir);
    assert!(matches!(
        comp1.reconcile().await.unwrap(),
        SyncOutcome::Updated { .. }
    ));

    let provider2 = velda_sync::Provider::LocalFile(velda_sync::LocalFileProvider::new(&dir));
    let socket2 = storage.path().join("edge_restart.sock");
    let mut comp2 = velda_sync::SyncComposition::new(provider2, storage.path(), &socket2);
    assert_eq!(comp2.reconcile().await.unwrap(), SyncOutcome::Unchanged);
}
