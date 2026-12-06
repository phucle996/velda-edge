mod common;

use common::make_test_cert;
use velda_tls::TlsError;
use velda_tls::pem::{parse_ca_bundle_pem, parse_certs_pem, parse_private_key_pem};

#[test]
fn parse_pem_valid() {
    let (cert_pem, key_pem) = make_test_cert(vec!["valid.example.com".into()]);

    assert_eq!(parse_certs_pem(&cert_pem).unwrap().len(), 1);
    assert!(
        !parse_private_key_pem(&key_pem)
            .unwrap()
            .secret_der()
            .is_empty()
    );
    assert_eq!(parse_ca_bundle_pem(&cert_pem).unwrap().len(), 1);
}

#[test]
fn parse_pem_invalid() {
    let (cert_pem, _) = make_test_cert(vec!["cert.test".into()]);

    assert!(matches!(
        parse_certs_pem("").unwrap_err(),
        TlsError::InvalidCertificate(_)
    ));
    assert!(matches!(
        parse_certs_pem("   \n\t  ").unwrap_err(),
        TlsError::InvalidCertificate(_)
    ));
    assert!(matches!(
        parse_certs_pem(
            "-----BEGIN CERTIFICATE-----\nNOT_VALID_BASE64_GARBAGE!@#$%\n-----END CERTIFICATE-----"
        )
        .unwrap_err(),
        TlsError::InvalidCertificate(_)
    ));

    assert!(matches!(
        parse_private_key_pem("").unwrap_err(),
        TlsError::InvalidPrivateKey(_)
    ));
    assert!(matches!(
        parse_private_key_pem("   \n  ").unwrap_err(),
        TlsError::InvalidPrivateKey(_)
    ));
    assert!(matches!(
        parse_private_key_pem(
            "-----BEGIN PRIVATE KEY-----\nNOT_VALID_KEY_CONTENT!@#$%\n-----END PRIVATE KEY-----"
        )
        .unwrap_err(),
        TlsError::InvalidPrivateKey(_)
    ));
    assert!(matches!(
        parse_private_key_pem(&cert_pem).unwrap_err(),
        TlsError::InvalidPrivateKey(_)
    ));

    assert!(matches!(
        parse_ca_bundle_pem(
            "-----BEGIN CERTIFICATE-----\nCORRUPTED_BUNDLE_BYTES\n-----END CERTIFICATE-----"
        )
        .unwrap_err(),
        TlsError::InvalidCertificate(_) | TlsError::InvalidCaBundle(_)
    ));
}
