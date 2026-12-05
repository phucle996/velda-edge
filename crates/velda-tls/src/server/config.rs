use std::sync::Arc;
use std::time::Duration;

use rustls::ServerConfig;
use rustls::server::WebPkiClientVerifier;

use super::resolver::SniResolver;
use crate::error::TlsError;
use crate::pem::{parse_certs_pem, parse_private_key_pem};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerTlsConfig {
    pub sni: Vec<String>,
    pub versions: Vec<String>,
    pub alpn: Vec<String>,
    pub cert_pem: String,
    pub key_pem: String,
    pub client_ca_pem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsServerParams {
    pub session_cache_capacity: usize,
    pub session_shards: usize,
    pub max_early_data_size: u32,
    pub send_tls13_tickets: usize,
    pub handshake_timeout: Duration,
}

impl TlsServerParams {
    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        Self {
            session_cache_capacity: ((topo.memory_bytes / (1024 * 1024)) * 2).clamp(1024, 65536),
            session_shards: topo.concurrency_shards,
            max_early_data_size: if topo.memory_bytes >= 2 * 1024 * 1024 * 1024 {
                16 * 1024
            } else {
                0
            },
            send_tls13_tickets: topo.available_cores.clamp(2, 8),
            handshake_timeout: Duration::from_secs(if topo.available_cores >= 8 { 5 } else { 10 }),
        }
    }

    pub fn from_hardware() -> Self {
        Self::for_topology(velda_core::hardware::global_hardware_topology())
    }

    pub fn with_session_cache_capacity(mut self, capacity: usize) -> Self {
        self.session_cache_capacity = capacity;
        self
    }

    pub fn with_session_shards(mut self, shards: usize) -> Self {
        self.session_shards = shards;
        self
    }

    pub fn with_max_early_data_size(mut self, size: u32) -> Self {
        self.max_early_data_size = size;
        self
    }

    pub fn with_send_tls13_tickets(mut self, tickets: usize) -> Self {
        self.send_tls13_tickets = tickets;
        self
    }

    pub fn with_handshake_timeout(mut self, timeout: Duration) -> Self {
        self.handshake_timeout = timeout;
        self
    }
}

fn finish_server_config(
    sni_resolver: SniResolver,
    client_root_store: Option<rustls::RootCertStore>,
    alpn_protocols: Vec<Vec<u8>>,
    versions: &[String],
    params: &TlsServerParams,
) -> Result<Arc<ServerConfig>, TlsError> {
    let protocol_versions = crate::version::resolve_protocol_versions(versions)?;
    let provider = crate::version::hardware_crypto_provider();

    let builder = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&protocol_versions)
        .map_err(|e| TlsError::InvalidCertificate(e.to_string()))?;

    let mut server_config = match client_root_store {
        Some(store) => {
            let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(store), provider)
                .build()
                .map_err(|e| TlsError::InvalidCaBundle(e.to_string()))?;
            builder
                .with_client_cert_verifier(verifier)
                .with_cert_resolver(Arc::new(sni_resolver))
        }
        None => builder
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(sni_resolver)),
    };

    server_config.alpn_protocols = alpn_protocols;
    server_config.max_early_data_size = params.max_early_data_size;
    server_config.send_tls13_tickets = params.send_tls13_tickets;
    server_config.session_storage = crate::server::session::ShardedServerSessionCache::with_shards(
        params.session_cache_capacity,
        params.session_shards,
    );

    Ok(Arc::new(server_config))
}

impl ServerTlsConfig {
    #[inline]
    pub fn build(servers: &[Self]) -> Result<Arc<ServerConfig>, TlsError> {
        Self::build_with_params(servers, &TlsServerParams::from_hardware())
    }

    pub fn build_with_params(
        servers: &[Self],
        params: &TlsServerParams,
    ) -> Result<Arc<ServerConfig>, TlsError> {
        let mut sni_resolver = SniResolver::new();
        let mut client_root_store = rustls::RootCertStore::empty();
        let requires_client_auth = servers.first().is_some_and(|s| s.client_ca_pem.is_some());
        let mut alpn_protocols = Vec::new();
        let mut all_versions = Vec::new();

        for server in servers {
            // QUIRK: Mixed mTLS and standard-TLS domains must not share the fallback composite
            // ServerConfig; otherwise fallback/QUIC paths could bypass client cert verification.
            let has_mtls = server.client_ca_pem.is_some();
            if servers.len() > 1 && has_mtls != requires_client_auth {
                continue;
            }

            let certs = parse_certs_pem(&server.cert_pem)?;
            let key = parse_private_key_pem(&server.key_pem)?;
            sni_resolver.add_certificate(&server.sni, certs, key)?;

            if let Some(ca_pem) = &server.client_ca_pem {
                for cert in parse_certs_pem(ca_pem)? {
                    client_root_store
                        .add(cert)
                        .map_err(|e| TlsError::InvalidCaBundle(e.to_string()))?;
                }
            }

            for alpn in &server.alpn {
                let alpn_bytes = alpn.as_bytes().to_vec();
                if !alpn_protocols.contains(&alpn_bytes) {
                    alpn_protocols.push(alpn_bytes);
                }
            }

            for v in &server.versions {
                if !all_versions.contains(v) {
                    all_versions.push(v.clone());
                }
            }
        }

        finish_server_config(
            sni_resolver,
            requires_client_auth.then_some(client_root_store),
            alpn_protocols,
            &all_versions,
            params,
        )
    }

    pub fn build_single(&self, params: &TlsServerParams) -> Result<Arc<ServerConfig>, TlsError> {
        let mut sni_resolver = SniResolver::new();
        let certs = parse_certs_pem(&self.cert_pem)?;
        let key = parse_private_key_pem(&self.key_pem)?;
        sni_resolver.add_certificate(&self.sni, certs, key)?;

        let client_root_store = match &self.client_ca_pem {
            Some(ca_pem) => {
                let mut store = rustls::RootCertStore::empty();
                for cert in parse_certs_pem(ca_pem)? {
                    store
                        .add(cert)
                        .map_err(|e| TlsError::InvalidCaBundle(e.to_string()))?;
                }
                Some(store)
            }
            None => None,
        };

        let alpn_protocols = self.alpn.iter().map(|a| a.as_bytes().to_vec()).collect();
        finish_server_config(
            sni_resolver,
            client_root_store,
            alpn_protocols,
            &self.versions,
            params,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_for_topology() {
        let topo_1c =
            velda_core::hardware::HardwareTopology::with_workers_and_memory(1, 1024 * 1024 * 1024);
        let p_1c = TlsServerParams::for_topology(&topo_1c);
        assert_eq!(p_1c.session_cache_capacity, 2048);
        assert_eq!(p_1c.session_shards, topo_1c.concurrency_shards);
        assert_eq!(p_1c.handshake_timeout, Duration::from_secs(10));

        let topo_16c = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            16,
            32 * 1024 * 1024 * 1024,
        );
        let p_16c = TlsServerParams::for_topology(&topo_16c);
        assert_eq!(p_16c.session_cache_capacity, 65536);
        assert_eq!(p_16c.session_shards, topo_16c.concurrency_shards);
        assert_eq!(p_16c.handshake_timeout, Duration::from_secs(5));
    }
}
