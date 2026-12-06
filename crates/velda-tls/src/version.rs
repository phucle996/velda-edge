use std::sync::{Arc, LazyLock};

use rustls::crypto::CryptoProvider;
use rustls::version::{TLS12, TLS13};
use rustls::{CipherSuite, DEFAULT_VERSIONS, SupportedProtocolVersion};

use crate::error::TlsError;

static HARDWARE_CRYPTO_PROVIDER: LazyLock<Arc<CryptoProvider>> = LazyLock::new(|| {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();

    #[cfg(any(
        all(
            target_arch = "x86_64",
            target_feature = "aes",
            target_feature = "pclmulqdq"
        ),
        all(target_arch = "aarch64", target_feature = "aes")
    ))]
    let has_hw_aes = true;

    #[cfg(not(any(
        all(
            target_arch = "x86_64",
            target_feature = "aes",
            target_feature = "pclmulqdq"
        ),
        all(target_arch = "aarch64", target_feature = "aes")
    )))]
    let has_hw_aes = false;

    if !has_hw_aes {
        provider.cipher_suites.sort_by_key(|suite| {
            let is_chacha = matches!(
                suite.suite(),
                CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
                    | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
                    | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
            );
            usize::from(!is_chacha)
        });
    }

    Arc::new(provider)
});

#[inline]
pub fn hardware_crypto_provider() -> Arc<CryptoProvider> {
    Arc::clone(&HARDWARE_CRYPTO_PROVIDER)
}

pub fn resolve_protocol_versions(
    versions: &[String],
) -> Result<Vec<&'static SupportedProtocolVersion>, TlsError> {
    if versions.is_empty() {
        return Ok(DEFAULT_VERSIONS.to_vec());
    }

    let mut has_tls12 = false;
    let mut has_tls13 = false;

    for v in versions {
        let trimmed = v.trim();
        if trimmed.eq_ignore_ascii_case("tls1.2")
            || trimmed.eq_ignore_ascii_case("tls12")
            || trimmed == "1.2"
        {
            has_tls12 = true;
        } else if trimmed.eq_ignore_ascii_case("tls1.3")
            || trimmed.eq_ignore_ascii_case("tls13")
            || trimmed == "1.3"
        {
            has_tls13 = true;
        } else {
            return Err(TlsError::UnsupportedProtocolVersion(
                trimmed.to_ascii_lowercase(),
            ));
        }
    }

    let mut result = Vec::with_capacity(2);
    if has_tls13 {
        result.push(&TLS13);
    }
    if has_tls12 {
        result.push(&TLS12);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_versions() {
        assert_eq!(
            resolve_protocol_versions(&[]).unwrap(),
            vec![&TLS13, &TLS12]
        );
        assert_eq!(
            resolve_protocol_versions(&["tls1.3".into()]).unwrap(),
            vec![&TLS13]
        );
        assert_eq!(
            resolve_protocol_versions(&["tls1.2".into()]).unwrap(),
            vec![&TLS12]
        );
        assert_eq!(
            resolve_protocol_versions(&["tls1.2".into(), "TLS1.3".into(), "tls1.2".into()])
                .unwrap(),
            vec![&TLS13, &TLS12]
        );
        assert!(matches!(
            resolve_protocol_versions(&["tls1.0".into()]),
            Err(TlsError::UnsupportedProtocolVersion(v)) if v == "tls1.0"
        ));
    }
}
