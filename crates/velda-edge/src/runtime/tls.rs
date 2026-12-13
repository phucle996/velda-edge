use velda_sync::domain::tls::TlsConfig;
use velda_tls::{
    ClientTlsConfig, ServerTlsConfig, TlsClientEngine, TlsServerEngine, TlsServerParams,
};

use crate::error::EdgeError;

pub fn compile_tls_server(
    tls_configs: &[TlsConfig],
    params: &TlsServerParams,
) -> Result<Option<TlsServerEngine>, EdgeError> {
    compile_tls_server_with_keyring(tls_configs, params, &velda_seal::SealKeyring::empty())
}

pub fn compile_tls_server_with_keyring(
    tls_configs: &[TlsConfig],
    params: &TlsServerParams,
    keyring: &velda_seal::SealKeyring,
) -> Result<Option<TlsServerEngine>, EdgeError> {
    if tls_configs.is_empty() {
        return Ok(None);
    }

    let mut server_configs: Vec<ServerTlsConfig> = Vec::with_capacity(tls_configs.len());
    for c in tls_configs {
        let key_pem = if velda_seal::is_sealed(&c.key_pem) {
            let aad = velda_seal::aad_tls(&c.id);
            keyring
                .unseal_string(&c.key_pem, aad.as_bytes())
                .map_err(|e| EdgeError::InvalidConfig {
                    detail: format!("Failed to unseal TLS '{}' key_pem: {e}", c.id),
                })?
        } else {
            c.key_pem.clone()
        };
        server_configs.push(ServerTlsConfig {
            sni: c.sni.clone(),
            versions: c.versions.clone(),
            alpn: c.alpn.clone(),
            cert_pem: c.cert_pem.clone(),
            key_pem,
            client_ca_pem: c.client_ca_pem.clone(),
        });
    }

    let res = TlsServerEngine::new_with_params(&server_configs, params).map_err(EdgeError::Tls);
    for cfg in &mut server_configs {
        // SAFETY: wiping unsealed private key PEM bytes before dropping the temporary String.
        unsafe { velda_seal::wipe_bytes(cfg.key_pem.as_bytes_mut()) };
    }
    Ok(Some(res?))
}

pub fn compile_tls_client(
    upstreams: &[velda_sync::domain::upstream::UpstreamConfig],
) -> Result<Option<TlsClientEngine>, EdgeError> {
    compile_tls_client_with_keyring(upstreams, &velda_seal::SealKeyring::empty())
}

pub fn compile_tls_client_with_keyring(
    upstreams: &[velda_sync::domain::upstream::UpstreamConfig],
    keyring: &velda_seal::SealKeyring,
) -> Result<Option<TlsClientEngine>, EdgeError> {
    let mut client_configs: Vec<ClientTlsConfig> = Vec::new();
    for u in upstreams {
        let Some(t) = u.tls.as_ref() else {
            continue;
        };
        let client_key_pem = match t.client_key_pem.as_deref() {
            Some(k) if velda_seal::is_sealed(k) => {
                let aad = velda_seal::aad_upstream(&u.id);
                Some(keyring.unseal_string(k, aad.as_bytes()).map_err(|e| {
                    EdgeError::InvalidConfig {
                        detail: format!("Failed to unseal upstream '{}' client_key_pem: {e}", u.id),
                    }
                })?)
            }
            Some(k) => Some(k.to_string()),
            None => None,
        };
        client_configs.push(ClientTlsConfig {
            sni: t.sni.clone(),
            versions: t.versions.clone(),
            alpn: t.alpn.clone(),
            ca_pem: t.ca_pem.clone(),
            client_cert_pem: t.client_cert_pem.clone(),
            client_key_pem,
            insecure_skip_verify: t.insecure_skip_verify,
        });
    }

    if client_configs.is_empty() {
        return Ok(None);
    }

    let res = TlsClientEngine::new(&client_configs).map_err(EdgeError::Tls);
    for cfg in &mut client_configs {
        if let Some(ref mut key_pem) = cfg.client_key_pem {
            // SAFETY: wiping unsealed client private key PEM bytes before drop.
            unsafe { velda_seal::wipe_bytes(key_pem.as_bytes_mut()) };
        }
    }
    Ok(Some(res?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::generate_simple_self_signed;

    #[test]
    fn compile_server() {
        let params = TlsServerParams::from_hardware();
        assert!(compile_tls_server(&[], &params).unwrap().is_none());

        let cert = generate_simple_self_signed(vec!["example.com".into()]).unwrap();
        let configs = vec![TlsConfig {
            id: "tls-example".into(),
            sni: vec!["example.com".into()],
            cert_pem: cert.cert.pem(),
            key_pem: cert.signing_key.serialize_pem(),
            client_ca_pem: None,
            versions: vec!["tls1.3".into()],
            alpn: vec!["h2".into(), "http/1.1".into()],
        }];
        assert!(compile_tls_server(&configs, &params).unwrap().is_some());
    }

    #[test]
    fn compile_client() {
        use velda_sync::domain::upstream::{
            EndpointConfig, LoadBalancerConfig, UpstreamConfig, UpstreamProtocolConfig,
            UpstreamTimeouts, UpstreamTlsConfig,
        };

        assert!(compile_tls_client(&[]).unwrap().is_none());

        let cert = generate_simple_self_signed(vec!["backend.internal".into()]).unwrap();
        let upstreams = vec![UpstreamConfig {
            id: "secure-backend".into(),
            mode: "endpoints".into(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".into(),
                application: "http2".into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: "127.0.0.1:8443".into(),
                weight: 1,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
            },
            timeouts: UpstreamTimeouts {
                connect_ms: 1000,
                idle_ms: 5000,
                request_ms: None,
            },
            health_check: None,
            tls: Some(UpstreamTlsConfig {
                ca_pem: Some(cert.cert.pem()),
                client_cert_pem: None,
                client_key_pem: None,
                versions: vec!["tls1.3".into()],
                alpn: vec!["h2".into()],
                sni: vec!["backend.internal".into()],
                insecure_skip_verify: false,
            }),
            pool: None,
            buffer: None,
        }];

        let engine = compile_tls_client(&upstreams).unwrap().unwrap();
        assert!(engine.contains_sni("backend.internal"));
        assert!(!engine.contains_sni("unknown.internal"));
        assert!(engine.get_connector("backend.internal").is_some());
    }
}
