use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use rustls::ServerConfig;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::server::TlsStream;

use super::config::{ServerTlsConfig, TlsServerParams};
use super::handshake::{TlsHandshakeInfo, extract_alpn, extract_handshake_info};
use super::ja4::compute_client_hello_signals_from_tls_records;
use super::resolver::SniConfigResolver;
use crate::error::TlsError;

const JA4_INLINE_CAPTURE_CAP: usize = 2048;
const MAX_JA4_CAPTURE_BYTES: usize = 32 * 1024;

#[derive(Debug)]
pub struct AcceptedTlsStream<IO> {
    pub stream: TlsStream<IO>,
    pub ja4: u64,
    pub tls_traits: u16,
}

struct Ja4CaptureIo<IO> {
    inner: IO,
    inline: [u8; JA4_INLINE_CAPTURE_CAP],
    inline_len: usize,
    overflow: Option<Vec<u8>>,
}

impl<IO> Ja4CaptureIo<IO> {
    #[inline]
    fn new(inner: IO) -> Self {
        Self {
            inner,
            inline: [0u8; JA4_INLINE_CAPTURE_CAP],
            inline_len: 0,
            overflow: None,
        }
    }

    #[inline]
    fn captured(&self) -> &[u8] {
        match self.overflow {
            Some(ref vec) => vec.as_slice(),
            None => &self.inline[..self.inline_len],
        }
    }

    #[inline]
    fn into_inner(self) -> IO {
        self.inner
    }

    fn record_bytes(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if let Some(ref mut vec) = self.overflow {
            let rem = MAX_JA4_CAPTURE_BYTES.saturating_sub(vec.len());
            if rem > 0 {
                vec.extend_from_slice(&data[..data.len().min(rem)]);
            }
            return;
        }

        if self.inline_len + data.len() <= JA4_INLINE_CAPTURE_CAP {
            self.inline[self.inline_len..self.inline_len + data.len()].copy_from_slice(data);
            self.inline_len += data.len();
            return;
        }

        if self.inline_len < MAX_JA4_CAPTURE_BYTES {
            let total_cap = (self.inline_len + data.len()).clamp(4096, MAX_JA4_CAPTURE_BYTES);
            let mut vec = Vec::with_capacity(total_cap);
            vec.extend_from_slice(&self.inline[..self.inline_len]);
            let rem = MAX_JA4_CAPTURE_BYTES.saturating_sub(vec.len());
            vec.extend_from_slice(&data[..data.len().min(rem)]);
            self.overflow = Some(vec);
        }
    }
}

impl<IO: AsyncRead + Unpin> AsyncRead for Ja4CaptureIo<IO> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let poll = Pin::new(&mut this.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &poll {
            let filled = buf.filled();
            if filled.len() > before {
                this.record_bytes(&filled[before..]);
            }
        }
        poll
    }
}

impl<IO: AsyncWrite + Unpin> AsyncWrite for Ja4CaptureIo<IO> {
    #[inline]
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    #[inline]
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    #[inline]
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }

    #[inline]
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    #[inline]
    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs)
    }
}

#[derive(Clone)]
pub struct TlsServerEngine {
    config: Arc<ServerConfig>,
    sni_configs: Option<Arc<SniConfigResolver>>,
    params: TlsServerParams,
}

impl std::fmt::Debug for TlsServerEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsServerEngine")
            .field("alpn_protocols", &self.config.alpn_protocols)
            .field("has_sni_configs", &self.sni_configs.is_some())
            .field("params", &self.params)
            .finish()
    }
}

impl TlsServerEngine {
    pub fn new(servers: &[ServerTlsConfig]) -> Result<Self, TlsError> {
        let params = TlsServerParams::from_hardware();
        Self::new_with_params(servers, &params)
    }

    pub fn new_with_params(
        servers: &[ServerTlsConfig],
        params: &TlsServerParams,
    ) -> Result<Self, TlsError> {
        let config = ServerTlsConfig::build_with_params(servers, params)?;
        let sni_configs = if servers.len() > 1 {
            let mut resolver = SniConfigResolver::new(config.clone());
            for server in servers {
                let single = server.build_single(params)?;
                resolver.add_config(&server.sni, single);
            }
            Some(Arc::new(resolver))
        } else {
            None
        };

        Ok(Self {
            config,
            sni_configs,
            params: params.clone(),
        })
    }

    pub fn from_config(config: Arc<ServerConfig>) -> Self {
        Self::from_config_with_params(config, TlsServerParams::from_hardware())
    }

    pub fn from_config_with_params(config: Arc<ServerConfig>, params: TlsServerParams) -> Self {
        Self {
            config,
            sni_configs: None,
            params,
        }
    }

    pub fn with_sni_configs(mut self, sni_configs: Arc<SniConfigResolver>) -> Self {
        self.sni_configs = Some(sni_configs);
        self
    }

    pub fn sni_configs(&self) -> Option<&Arc<SniConfigResolver>> {
        self.sni_configs.as_ref()
    }

    pub async fn accept<IO>(&self, stream: IO) -> Result<AcceptedTlsStream<IO>, TlsError>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        self.accept_with_timeout(stream, self.params.handshake_timeout)
            .await
    }

    pub async fn accept_with_timeout<IO>(
        &self,
        stream: IO,
        timeout: std::time::Duration,
    ) -> Result<AcceptedTlsStream<IO>, TlsError>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        tokio::time::timeout(timeout, async move {
            let lazy = tokio_rustls::LazyConfigAcceptor::new(
                rustls::server::Acceptor::default(),
                Ja4CaptureIo::new(stream),
            );
            let start = lazy
                .await
                .map_err(|e| TlsError::HandshakeFailed(e.to_string()))?;
            let tokio_rustls::StartHandshake { accepted, io, .. } = start;

            let config = self.sni_configs.as_ref().map_or_else(
                || self.config.clone(),
                |resolver| resolver.resolve(accepted.client_hello().server_name()),
            );

            let signals = compute_client_hello_signals_from_tls_records(io.captured());
            if signals.ja4 == 0 {
                return Err(TlsError::HandshakeFailed(
                    "TLS ClientHello missing mandatory JA4 fingerprint".to_string(),
                ));
            }

            let raw_stream = io.into_inner();
            let tls_stream = tokio_rustls::StartHandshake::from_parts(accepted, raw_stream)
                .into_stream(config)
                .await
                .map_err(|e| TlsError::HandshakeFailed(e.to_string()))?;

            Ok(AcceptedTlsStream {
                stream: tls_stream,
                ja4: signals.ja4,
                tls_traits: signals.tls_traits,
            })
        })
        .await
        .map_err(|_| {
            TlsError::HandshakeFailed(format!(
                "Downstream TLS handshake timed out after {:?}",
                timeout
            ))
        })?
    }

    pub fn params(&self) -> &TlsServerParams {
        &self.params
    }

    pub fn config(&self) -> &Arc<ServerConfig> {
        &self.config
    }

    pub fn build_quic_config(&self) -> Result<quinn_proto::ServerConfig, TlsError> {
        crate::server::quic::build_quic_server_config(self.config.clone())
    }

    #[inline]
    pub fn extract_alpn<IO>(stream: &TlsStream<IO>) -> Option<std::borrow::Cow<'static, str>> {
        extract_alpn(stream)
    }

    pub fn extract_handshake_info<IO>(stream: &TlsStream<IO>) -> TlsHandshakeInfo {
        extract_handshake_info(stream)
    }
}
