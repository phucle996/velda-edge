use std::collections::HashSet;
use std::path::Path;

use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use x509_parser::extensions::{GeneralName, ParsedExtension};
use x509_parser::oid_registry::OID_X509_COMMON_NAME;
use x509_parser::parse_x509_certificate;

pub use super::DomainHeader;
use super::{compile_vlda_artifact, persist_domain_artifacts, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;

const CURRENT_COMPILER_VERSION: u32 = 1;
const TAG_TLS: [u8; 8] = *b"TLS\0\0\0\0\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub tls: Vec<TlsConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsConfig {
    #[serde(default)]
    pub sni: Vec<String>,
    pub cert_pem: String,
    pub key_pem: String,
    #[serde(default)]
    pub client_ca_pem: Option<String>,
    #[serde(default)]
    pub versions: Vec<String>,
    #[serde(default)]
    pub alpn: Vec<String>,
}

fn validate_tls_invariants(tls_list: &[TlsConfig]) -> Result<(), SyncError> {
    for (idx, item) in tls_list.iter().enumerate() {
        if item.sni.is_empty() {
            return Err(SyncError::Compile {
                domain: "tls".into(),
                reason: format!(
                    "Compiled TLS config at index {idx} has an empty SNI list; TLS handshake cannot be routed without SNI"
                ),
            });
        }
        for sni in &item.sni {
            if sni.trim().is_empty() {
                return Err(SyncError::Compile {
                    domain: "tls".into(),
                    reason: format!(
                        "Compiled TLS config at index {idx} contains an empty SNI entry"
                    ),
                });
            }
        }
    }

    Ok(())
}

pub fn parse_tls(payload: &[u8]) -> Result<Vec<TlsConfig>, SyncError> {
    let file: TlsFile = serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
        domain: "tls".into(),
        reason: e.to_string(),
    })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "tls".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file.tls)
}

pub(crate) fn is_supported_tls_version(v: &str) -> bool {
    matches!(v, "tls1.2" | "tls1.3" | "tlsv1.2" | "tlsv1.3")
}

fn is_valid_domain_sni(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(' ')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' || c == '*')
}

pub(crate) fn extract_cert_snis(cert_pem: &str) -> Result<Vec<String>, SyncError> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert_pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SyncError::Validation {
            domain: "tls".into(),
            reason: format!("Failed to parse certificate PEM: {e}"),
        })?;

    let Some(leaf_der) = certs.first() else {
        return Err(SyncError::Validation {
            domain: "tls".into(),
            reason: "Certificate PEM contains no certificates".into(),
        });
    };

    let (_, x509) =
        parse_x509_certificate(leaf_der.as_ref()).map_err(|e| SyncError::Validation {
            domain: "tls".into(),
            reason: format!("Failed to parse X.509 DER certificate: {e}"),
        })?;

    let mut snis = Vec::new();

    for ext in x509.extensions() {
        let ParsedExtension::SubjectAlternativeName(san) = ext.parsed_extension() else {
            continue;
        };
        for name in &san.general_names {
            let GeneralName::DNSName(dns) = name else {
                continue;
            };
            let s = dns.trim().to_ascii_lowercase();
            if is_valid_domain_sni(&s) && !snis.contains(&s) {
                snis.push(s);
            }
        }
    }

    if snis.is_empty() {
        for rdn in x509.subject().iter_rdn() {
            for attr in rdn.iter() {
                if attr.attr_type() == &OID_X509_COMMON_NAME
                    && let Ok(cn) = attr.as_str()
                {
                    let s = cn.trim().to_ascii_lowercase();
                    if is_valid_domain_sni(&s) && !snis.contains(&s) {
                        snis.push(s);
                    }
                }
            }
        }
    }

    if snis.is_empty() {
        return Err(SyncError::Validation {
            domain: "tls".into(),
            reason: "Certificate does not contain any DNS Subject Alternative Name (SAN) or Common Name (CN); TLS handshake would be rejected".into(),
        });
    }

    Ok(snis)
}

pub(crate) fn validate_private_key_pem(key_pem: &str) -> Result<(), SyncError> {
    PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).map_err(|e| SyncError::Validation {
        domain: "tls".into(),
        reason: format!("Failed to parse private key PEM: {e}"),
    })?;

    Ok(())
}

pub(crate) fn validate_ca_bundle_pem(ca_pem: &str) -> Result<(), SyncError> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(ca_pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| SyncError::Validation {
            domain: "tls".into(),
            reason: format!("Failed to parse CA certificate PEM: {e}"),
        })?;

    if certs.is_empty() {
        return Err(SyncError::Validation {
            domain: "tls".into(),
            reason: "CA certificate PEM contains no certificates".into(),
        });
    }

    Ok(())
}

pub fn validate_tls(tls: &mut [TlsConfig]) -> Result<(), SyncError> {
    let mut seen_snis = HashSet::new();

    for item in tls.iter_mut() {
        trim_in_place(&mut item.cert_pem);
        trim_in_place(&mut item.key_pem);

        if item.cert_pem.is_empty() {
            return Err(SyncError::Validation {
                domain: "tls".into(),
                reason: "TLS cert_pem cannot be empty".into(),
            });
        }

        if item.key_pem.is_empty() {
            return Err(SyncError::Validation {
                domain: "tls".into(),
                reason: "TLS key_pem cannot be empty".into(),
            });
        }

        let snis = extract_cert_snis(&item.cert_pem)?;
        for sni in &snis {
            if !seen_snis.insert(sni.clone()) {
                return Err(SyncError::Validation {
                    domain: "tls".into(),
                    reason: format!("Duplicate TLS SNI '{sni}' extracted across certificates"),
                });
            }
        }
        item.sni = snis;

        validate_private_key_pem(&item.key_pem)?;

        if let Some(ca) = &mut item.client_ca_pem {
            trim_in_place(ca);
            if ca.is_empty() {
                return Err(SyncError::Validation {
                    domain: "tls".into(),
                    reason: "TLS client_ca_pem cannot be empty when specified".into(),
                });
            }
            validate_ca_bundle_pem(ca)?;
        }

        for v in &mut item.versions {
            trim_in_place(v);
            v.make_ascii_lowercase();
            if !is_supported_tls_version(v) {
                return Err(SyncError::Validation {
                    domain: "tls".into(),
                    reason: format!(
                        "Unsupported TLS version '{v}' in TLS configuration; must be tls1.2 or tls1.3"
                    ),
                });
            }
        }

        for alpn in &mut item.alpn {
            trim_in_place(alpn);
            alpn.make_ascii_lowercase();
            if alpn.is_empty() {
                return Err(SyncError::Validation {
                    domain: "tls".into(),
                    reason: "ALPN entry cannot be empty in TLS configuration".into(),
                });
            }
        }
    }

    Ok(())
}

pub fn compile_tls_to_binary(
    tls: &[TlsConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    let mut compiled_tls = Vec::with_capacity(tls.len());
    for item in tls {
        let mut entry = item.clone();
        if entry.sni.is_empty() {
            entry.sni = extract_cert_snis(&entry.cert_pem)?;
        }
        compiled_tls.push(entry);
    }

    validate_tls_invariants(&compiled_tls)?;

    compile_vlda_artifact(
        "tls",
        TAG_TLS,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        0,
        &compiled_tls,
    )
}

pub fn unpack_tls_from_binary(bytes: &[u8]) -> Result<(DomainHeader, Vec<TlsConfig>), SyncError> {
    let (header, tls): (DomainHeader, Vec<TlsConfig>) =
        unpack_vlda_artifact("tls", TAG_TLS, None, bytes)?;
    validate_tls_invariants(&tls)?;
    Ok((header, tls))
}

pub fn persist_tls(
    storage_dir: &Path,
    json_bytes: &[u8],
    bin_bytes: &[u8],
) -> Result<(), SyncError> {
    persist_domain_artifacts(storage_dir, "tls", json_bytes, bin_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::generate_simple_self_signed;
    use tempfile::tempdir;

    fn make_test_cert(sans: Vec<String>) -> (String, String) {
        let certified_key = generate_simple_self_signed(sans).unwrap();
        (
            certified_key.cert.pem(),
            certified_key.signing_key.serialize_pem(),
        )
    }

    #[test]
    fn extract_snis() {
        let (cert_pem, key_pem) =
            make_test_cert(vec!["api.example.com".into(), "gateway.example.com".into()]);

        let snis = extract_cert_snis(&cert_pem).unwrap();
        assert_eq!(snis, vec!["api.example.com", "gateway.example.com"]);
        validate_private_key_pem(&key_pem).unwrap();
    }

    #[test]
    fn parse_validate_roundtrip() {
        let tmp = tempdir().unwrap();
        let (server_cert, server_key) = make_test_cert(vec!["api.example.com".into()]);
        let (ca_cert, _) = make_test_cert(vec!["client-ca.internal".into()]);

        let json = serde_json::json!({
            "schema_version": 1,
            "tls": [
                {
                    "cert_pem": server_cert,
                    "key_pem": server_key,
                    "client_ca_pem": ca_cert,
                    "versions": ["TLS1.3"],
                    "alpn": ["H2"]
                }
            ]
        });

        let raw = serde_json::to_vec(&json).unwrap();
        let mut tls = parse_tls(&raw).unwrap();
        validate_tls(&mut tls).unwrap();
        assert_eq!(tls[0].versions[0], "tls1.3");
        assert_eq!(tls[0].alpn[0], "h2");

        let bin = compile_tls_to_binary(&tls, 42, [0xAAu8; 32]).unwrap();
        let (header, restored) = unpack_tls_from_binary(&bin).unwrap();
        assert_eq!(header.revision, 42);
        assert_eq!(restored[0].sni, vec!["api.example.com"]);

        persist_tls(tmp.path(), &raw, &bin).unwrap();
        assert!(tmp.path().join("config/tls.json").exists());
        assert!(tmp.path().join("runtime/tls.bin").exists());
    }

    #[test]
    fn reject_duplicate_sni() {
        let (cert1, key1) = make_test_cert(vec!["common.example.com".into()]);
        let (cert2, key2) = make_test_cert(vec!["common.example.com".into()]);

        let mut tls = vec![
            TlsConfig {
                sni: vec![],
                cert_pem: cert1,
                key_pem: key1,
                client_ca_pem: None,
                versions: vec![],
                alpn: vec![],
            },
            TlsConfig {
                sni: vec![],
                cert_pem: cert2,
                key_pem: key2,
                client_ca_pem: None,
                versions: vec![],
                alpn: vec![],
            },
        ];

        let err = validate_tls(&mut tls).unwrap_err();
        assert!(err.to_string().contains("Duplicate TLS SNI"));
    }

    #[test]
    fn reject_invalid_cert() {
        let mut tls = vec![TlsConfig {
            sni: vec![],
            cert_pem: "NOT_A_VALID_PEM".into(),
            key_pem: "NOT_A_VALID_KEY".into(),
            client_ca_pem: None,
            versions: vec![],
            alpn: vec![],
        }];

        assert!(matches!(
            validate_tls(&mut tls),
            Err(SyncError::Validation { .. })
        ));
    }

    #[test]
    fn reject_empty_sni() {
        let (cert, key) = make_test_cert(vec!["valid.com".into()]);

        let empty_sni = vec![TlsConfig {
            sni: vec![],
            versions: vec!["tls1.3".into()],
            alpn: vec!["h2".into()],
            cert_pem: cert,
            key_pem: key,
            client_ca_pem: None,
        }];
        let err = validate_tls_invariants(&empty_sni).unwrap_err();
        assert!(err.to_string().contains("empty SNI list"));

        let bin = compile_vlda_artifact(
            "tls",
            TAG_TLS,
            CURRENT_COMPILER_VERSION,
            1,
            [0u8; 32],
            0,
            &empty_sni,
        )
        .unwrap();
        let err = unpack_tls_from_binary(&bin).unwrap_err();
        assert!(err.to_string().contains("empty SNI list"));
    }
}
