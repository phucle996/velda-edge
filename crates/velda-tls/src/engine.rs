use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::client::TlsStream as ClientTlsStream;

use crate::client::{ClientTlsConfig, TlsClientEngine};
use crate::error::TlsError;
use crate::server::{AcceptedTlsStream, ServerTlsConfig, TlsServerEngine, TlsServerParams};

#[derive(Debug, Clone)]
pub struct TlsEngine {
    server: Option<TlsServerEngine>,
    client: TlsClientEngine,
}

impl TlsEngine {
    pub fn new(
        servers: &[ServerTlsConfig],
        upstreams: &[ClientTlsConfig],
    ) -> Result<Self, TlsError> {
        let params = TlsServerParams::from_hardware();
        Self::new_with_params(servers, upstreams, &params)
    }

    pub fn new_with_params(
        servers: &[ServerTlsConfig],
        upstreams: &[ClientTlsConfig],
        params: &TlsServerParams,
    ) -> Result<Self, TlsError> {
        let server = if !servers.is_empty() {
            Some(TlsServerEngine::new_with_params(servers, params)?)
        } else {
            None
        };
        let client = TlsClientEngine::new(upstreams)?;
        Ok(Self { server, client })
    }

    pub async fn accept<IO>(&self, stream: IO) -> Result<AcceptedTlsStream<IO>, TlsError>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        let server = self.server.as_ref().ok_or_else(|| {
            TlsError::HandshakeFailed("No downstream TLS servers configured".into())
        })?;
        server.accept(stream).await
    }

    pub async fn connect<IO>(&self, sni: &str, stream: IO) -> Result<ClientTlsStream<IO>, TlsError>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        self.client.connect(sni, stream).await
    }

    pub fn server(&self) -> Option<&TlsServerEngine> {
        self.server.as_ref()
    }

    pub fn client(&self) -> &TlsClientEngine {
        &self.client
    }
}
