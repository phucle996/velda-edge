use velda_tls::TlsError;

#[test]
fn error_display() {
    assert!(
        TlsError::SniNotFound("missing.domain.com".into())
            .to_string()
            .contains("missing.domain.com")
    );
    assert!(
        TlsError::NoSniProvided
            .to_string()
            .contains("No SNI was provided")
    );
    assert!(
        TlsError::UpstreamTargetNotFound("target.local".into())
            .to_string()
            .contains("target.local")
    );
    assert!(
        TlsError::UnsupportedProtocolVersion("tls1.1".into())
            .to_string()
            .contains("tls1.1")
    );
}
