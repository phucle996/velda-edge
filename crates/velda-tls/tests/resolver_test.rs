mod common;

use common::make_test_cert;
use rustls::pki_types::PrivateKeyDer;
use velda_tls::pem::{parse_certs_pem, parse_private_key_pem};
use velda_tls::{ServerTlsConfig, SniConfigResolver, SniResolver, TlsServerParams};

#[test]
fn sni_resolver_lookup() {
    let mut resolver = SniResolver::new();

    let (exact_cert, exact_key) = make_test_cert(vec!["api.example.com".into()]);
    resolver
        .add_certificate(
            &["api.example.com".into()],
            parse_certs_pem(&exact_cert).unwrap(),
            parse_private_key_pem(&exact_key).unwrap(),
        )
        .unwrap();

    let (wild_cert, wild_key) = make_test_cert(vec!["*.internal.net".into()]);
    resolver
        .add_certificate(
            &["*.internal.net".into()],
            parse_certs_pem(&wild_cert).unwrap(),
            parse_private_key_pem(&wild_key).unwrap(),
        )
        .unwrap();

    let (trim_cert, trim_key) = make_test_cert(vec!["trimmed.org".into()]);
    resolver
        .add_certificate(
            &["  trimmed.org  ".into()],
            parse_certs_pem(&trim_cert).unwrap(),
            parse_private_key_pem(&trim_key).unwrap(),
        )
        .unwrap();

    assert_eq!(resolver.exact_len(), 2);
    assert_eq!(resolver.wildcard_len(), 1);

    assert!(resolver.lookup("api.example.com").is_some());
    assert!(resolver.lookup("API.EXAMPLE.COM").is_none());
    assert!(resolver.lookup("svc1.internal.net").is_some());
    assert!(resolver.lookup("AUTH.INTERNAL.NET").is_none());
    assert!(resolver.lookup("deep.sub.internal.net").is_none());
    assert!(resolver.lookup("trimmed.org").is_some());
    assert!(resolver.lookup("  trimmed.org  ").is_some());
    assert!(resolver.lookup("unknown.com").is_none());
    assert!(resolver.lookup("").is_none());
    assert!(resolver.lookup("   ").is_none());

    let corrupted_key = PrivateKeyDer::Pkcs8(vec![0x00, 0x01, 0x02].into());
    assert!(
        resolver
            .add_certificate(
                &["test.org".into()],
                parse_certs_pem(&trim_cert).unwrap(),
                corrupted_key,
            )
            .is_err()
    );
}

#[test]
fn sni_config_resolver_lookup() {
    let (cert_pem, key_pem) = make_test_cert(vec!["default.com".into()]);
    let params = TlsServerParams::from_hardware();
    let default_cfg = ServerTlsConfig {
        sni: vec!["default.com".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["http/1.1".into()],
        cert_pem: cert_pem.clone(),
        key_pem: key_pem.clone(),
        client_ca_pem: None,
    }
    .build_single(&params)
    .unwrap();

    let h2_cfg = ServerTlsConfig {
        sni: vec!["api.service.net".into(), "*.h2.service.net".into()],
        versions: vec!["tls1.3".into()],
        alpn: vec!["h2".into()],
        cert_pem,
        key_pem,
        client_ca_pem: None,
    }
    .build_single(&params)
    .unwrap();

    let mut resolver = SniConfigResolver::new(default_cfg);
    resolver.add_config(
        &["api.service.net".into(), "*.h2.service.net".into()],
        h2_cfg,
    );

    assert_eq!(resolver.exact_len(), 1);
    assert_eq!(resolver.wildcard_len(), 1);
    assert_eq!(
        resolver.resolve(Some("api.service.net")).alpn_protocols,
        vec![b"h2".to_vec()]
    );
    assert_eq!(
        resolver.resolve(Some("API.SERVICE.NET")).alpn_protocols,
        vec![b"http/1.1".to_vec()]
    );
    assert_eq!(
        resolver
            .resolve(Some("node1.h2.service.net"))
            .alpn_protocols,
        vec![b"h2".to_vec()]
    );
    assert_eq!(
        resolver
            .resolve(Some("deep.sub.h2.service.net"))
            .alpn_protocols,
        vec![b"http/1.1".to_vec()]
    );
    assert_eq!(
        resolver.resolve(None).alpn_protocols,
        vec![b"http/1.1".to_vec()]
    );
    assert_eq!(
        resolver.resolve(Some("unknown.domain.com")).alpn_protocols,
        vec![b"http/1.1".to_vec()]
    );
}
