use std::sync::Arc;

use rustls::ClientConfig;

use crate::error::TlsError;
use crate::pem::{parse_ca_bundle_pem, parse_certs_pem, parse_private_key_pem};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientTlsConfig {
    pub sni: Vec<String>,
    pub versions: Vec<String>,
    pub alpn: Vec<String>,
    pub ca_pem: Option<String>,
    pub client_cert_pem: Option<String>,
    pub client_key_pem: Option<String>,
    pub insecure_skip_verify: bool,
}

impl ClientTlsConfig {
    pub fn build(&self) -> Result<Arc<ClientConfig>, TlsError> {
        let protocol_versions = crate::version::resolve_protocol_versions(&self.versions)?;

        let builder =
            ClientConfig::builder_with_provider(crate::version::hardware_crypto_provider())
                .with_protocol_versions(&protocol_versions)
                .map_err(|e| TlsError::InvalidCertificate(e.to_string()))?;

        let builder = if self.insecure_skip_verify {
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(crate::client::InsecureCertVerifier))
        } else {
            let root_store = match &self.ca_pem {
                Some(ca_pem) => parse_ca_bundle_pem(ca_pem)?,
                None => rustls::RootCertStore::empty(),
            };
            builder.with_root_certificates(root_store)
        };

        let mut client_config = match (&self.client_cert_pem, &self.client_key_pem) {
            (Some(cert_pem), Some(key_pem)) => {
                let certs = parse_certs_pem(cert_pem)?;
                let key = parse_private_key_pem(key_pem)?;
                builder
                    .with_client_auth_cert(certs, key)
                    .map_err(|e| TlsError::InvalidPrivateKey(e.to_string()))?
            }
            (None, None) => builder.with_no_client_auth(),
            (Some(_), None) => {
                return Err(TlsError::InvalidPrivateKey(
                    "client_cert_pem was provided but client_key_pem is missing".into(),
                ));
            }
            (None, Some(_)) => {
                return Err(TlsError::InvalidCertificate(
                    "client_key_pem was provided but client_cert_pem is missing".into(),
                ));
            }
        };

        if !self.alpn.is_empty() {
            client_config.alpn_protocols =
                self.alpn.iter().map(|s| s.as_bytes().to_vec()).collect();
        }

        Ok(Arc::new(client_config))
    }
}
