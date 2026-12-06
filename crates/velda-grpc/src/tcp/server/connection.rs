use tokio::io::{AsyncRead, AsyncWrite};
use velda_http2::proto::hpack::H2ForwardingAddrs;
use velda_http2::server::connection::Http2ServerConnection;

use super::responder::GrpcResponder;
use super::stream::GrpcServerStream;
use crate::config::GrpcConfig;
use crate::outcome::GrpcOutcome;

pub struct GrpcServerConnection {
    inner: Http2ServerConnection,
}

impl GrpcServerConnection {
    pub async fn handshake<IO>(stream: IO, config: &GrpcConfig) -> Result<Self, GrpcOutcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let h2_cfg = config.to_http2_config();
        let inner = Http2ServerConnection::handshake(stream, h2_cfg)
            .await
            .map_err(GrpcOutcome::from_http2)?;
        Ok(Self { inner })
    }

    pub async fn handshake_with_forwarding<IO>(
        stream: IO,
        config: &GrpcConfig,
        forwarding: H2ForwardingAddrs,
    ) -> Result<Self, GrpcOutcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let h2_cfg = config.to_http2_config();
        let inner = Http2ServerConnection::handshake_with_forwarding(stream, h2_cfg, forwarding)
            .await
            .map_err(GrpcOutcome::from_http2)?;
        Ok(Self { inner })
    }

    #[inline]
    pub fn try_accept(&mut self) -> Result<Option<GrpcServerStream>, GrpcOutcome> {
        let Some(res) = self.inner.try_accept_streaming_request() else {
            return Ok(None);
        };
        match res.map_err(GrpcOutcome::from_http2)? {
            Some((head, receiver, responder)) => Ok(Some(GrpcServerStream {
                head,
                receiver,
                respond: GrpcResponder::new(responder),
            })),
            None => Ok(None),
        }
    }

    pub async fn accept(&mut self) -> Result<Option<GrpcServerStream>, GrpcOutcome> {
        let Some((head, receiver, responder)) = self
            .inner
            .accept_streaming_request()
            .await
            .map_err(GrpcOutcome::from_http2)?
        else {
            return Ok(None);
        };
        Ok(Some(GrpcServerStream {
            head,
            receiver,
            respond: GrpcResponder::new(responder),
        }))
    }
}
