mod common;

use std::fs;
use tempfile::tempdir;
use velda_sync::{SyncError, SyncOutcome};

#[tokio::test]
async fn invalid_manifests() {
    let tmp = tempdir().unwrap();
    let (mut comp, _storage) = common::make_composition(tmp.path());
    assert!(matches!(
        comp.reconcile().await,
        Err(SyncError::Manifest(_))
    ));

    for bad_content in [
        "NOT VALID JSON {{{",
        "",
        r#"{ "schema_version": 1, "revision": 1 }"#,
    ] {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join("manifest.json"), bad_content).unwrap();
        let (mut comp, _storage) = common::make_composition(tmp.path());
        assert!(comp.reconcile().await.is_err());
    }
}

#[tokio::test]
async fn missing_required_file() {
    let tmp = tempdir().unwrap();
    common::write_manifest(
        tmp.path(),
        1,
        &[
            ("routes", "routes.json", true),
            ("listeners", "listeners.json", true),
        ],
    );
    fs::write(
        tmp.path().join("listeners.json"),
        r#"{ "schema_version": 1, "listeners": [] }"#,
    )
    .unwrap();

    let (mut comp, _storage) = common::make_composition(tmp.path());
    assert!(matches!(
        comp.reconcile().await,
        Err(SyncError::Manifest(_))
    ));
}

#[tokio::test]
async fn empty_file_list() {
    let tmp = tempdir().unwrap();
    common::write_manifest(tmp.path(), 1, &[]);

    let (mut comp, _storage) = common::make_composition(tmp.path());
    assert_eq!(comp.reconcile().await.unwrap(), SyncOutcome::Unchanged);
}

#[tokio::test]
async fn unknown_domain() {
    let tmp = tempdir().unwrap();
    common::write_manifest(tmp.path(), 1, &[("firewalls", "firewalls.json", true)]);
    fs::write(tmp.path().join("firewalls.json"), r#"{ "firewalls": [] }"#).unwrap();

    let (mut comp, _storage) = common::make_composition(tmp.path());
    assert!(matches!(
        comp.reconcile().await,
        Err(SyncError::Manifest(msg)) if msg.contains("Unsupported domain")
    ));
}

#[tokio::test]
async fn missing_optional_skipped() {
    let tmp = tempdir().unwrap();
    common::write_manifest(
        tmp.path(),
        1,
        &[("routes", "routes.json", true), ("tls", "tls.json", false)],
    );
    fs::write(
        tmp.path().join("routes.json"),
        r#"{ "schema_version": 1, "routes": [] }"#,
    )
    .unwrap();

    let (mut comp, storage) = common::make_composition(tmp.path());
    assert!(comp.reconcile().await.is_ok());
    assert!(storage.path().join("runtime/routes.bin").exists());
    assert!(!storage.path().join("runtime/tls.bin").exists());
}
