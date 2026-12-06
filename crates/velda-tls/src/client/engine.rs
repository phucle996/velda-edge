use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use super::config::ClientTlsConfig;
use crate::error::TlsError;

pub async fn connect<IO>(
    stream: IO,
    config: &Arc<ClientConfig>,
    sni: &str,
) -> Result<TlsStream<IO>, TlsError>
where
    IO: AsyncRead + AsyncWrite + Unpin,
{
    let connector = TlsConnector::from(config.clone());
    let server_name = ServerName::try_from(sni.trim().to_string())
        .map_err(|_| TlsError::SniNotFound(format!("Invalid DNS name for SNI: {sni}")))?;

    connector
        .connect(server_name, stream)
        .await
        .map_err(|e| TlsError::HandshakeFailed(e.to_string()))
}

#[derive(Clone)]
pub struct TlsClientEngine {
    connectors: HashMap<String, (Arc<ClientConfig>, TlsConnector, ServerName<'static>)>,
}

impl fmt::Debug for TlsClientEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsClientEngine")
            .field(
                "configured_snis",
                &self.connectors.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl TlsClientEngine {
    pub fn new(upstreams: &[ClientTlsConfig]) -> Result<Self, TlsError> {
        let mut connectors = HashMap::new();

        for upstream in upstreams {
            let client_config = upstream.build()?;
            let connector = TlsConnector::from(client_config.clone());

            for sni in &upstream.sni {
                let trimmed = sni.trim();
                if trimmed.starts_with('*') {
                    continue;
                }
                let server_name = ServerName::try_from(trimmed.to_string()).map_err(|_| {
                    TlsError::SniNotFound(format!("Invalid DNS name for upstream SNI: {sni}"))
                })?;
                connectors.insert(
                    trimmed.to_string(),
                    (client_config.clone(), connector.clone(), server_name),
                );
            }
        }

        Ok(Self { connectors })
    }

    pub async fn connect<IO>(&self, sni: &str, stream: IO) -> Result<TlsStream<IO>, TlsError>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        let (_, connector, server_name) = self
            .connectors
            .get(sni.trim())
            .ok_or_else(|| TlsError::UpstreamTargetNotFound(sni.to_string()))?;

        connector
            .connect(server_name.clone(), stream)
            .await
            .map_err(|e| TlsError::HandshakeFailed(e.to_string()))
    }

    #[inline]
    pub fn contains_sni(&self, sni: &str) -> bool {
        self.connectors.contains_key(sni.trim())
    }

    #[inline]
    pub fn get_connector(&self, sni: &str) -> Option<(&Arc<ClientConfig>, &TlsConnector)> {
        self.connectors
            .get(sni.trim())
            .map(|(cfg, conn, _)| (cfg, conn))
    }

    pub fn len(&self) -> usize {
        self.connectors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.connectors.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_case_sensitive() {
        let upstream = ClientTlsConfig {
            sni: vec!["Service.Internal".to_string()],
            insecure_skip_verify: true,
            ..Default::default()
        };
        let engine = TlsClientEngine::new(&[upstream]).unwrap();

        assert!(engine.contains_sni("Service.Internal"));
        assert!(engine.get_connector("Service.Internal").is_some());
        assert!(!engine.contains_sni("service.internal"));
        assert!(engine.get_connector("service.internal").is_none());
        assert!(!engine.contains_sni("SERVICE.INTERNAL"));
    }
}
