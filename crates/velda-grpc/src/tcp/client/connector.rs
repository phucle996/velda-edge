use std::time::Duration;

use http::Uri;
use velda_core::{HeaderWorkspace, HttpMethod, L7Request, L7Response};
use velda_http2::client::connection::{Http2Client, Http2ClientSendStream, Http2ResponseFuture};
use velda_tls::TlsClientEngine;

use crate::config::GrpcConfig;
use crate::outcome::GrpcOutcome;

#[derive(Clone)]
pub struct GrpcUpstreamConnector {
    client: Http2Client,
    target: Option<(u128, u16)>,
}

async fn handshake_h2<S>(
    stream: S,
    h2_cfg: &velda_http2::config::Http2Config,
    timeout: Option<Duration>,
    driver_runtime: Option<&tokio::runtime::Handle>,
    timeout_msg: &'static str,
) -> Result<Http2Client, GrpcOutcome>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let fut = Http2Client::handshake(stream, h2_cfg, driver_runtime);
    match timeout {
        Some(to) => tokio::time::timeout(to, fut)
            .await
            .map_err(|_| {
                GrpcOutcome::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    timeout_msg,
                ))
            })?
            .map_err(GrpcOutcome::from_http2),
        None => fut.await.map_err(GrpcOutcome::from_http2),
    }
}

impl GrpcUpstreamConnector {
    #[inline(always)]
    pub fn target(&self) -> Option<(u128, u16)> {
        self.target
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        self.client.is_healthy()
    }

    #[inline(always)]
    pub fn with_target(mut self, target_ip: u128, target_port_be: u16) -> Self {
        self.target = Some((target_ip, target_port_be));
        self
    }

    #[inline]
    pub async fn ready(&mut self) -> Result<(), GrpcOutcome> {
        if self.client.is_healthy() {
            Ok(())
        } else {
            Err(GrpcOutcome::Transport {
                refused_or_goaway: true,
                detail: "HTTP/2 connection closed".into(),
            })
        }
    }

    pub async fn connect(
        target_ip: u128,
        target_port_be: u16,
        tls: Option<(&TlsClientEngine, &str)>,
        config: &GrpcConfig,
        timeout: Option<Duration>,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Self, GrpcOutcome> {
        let connect_timeout = timeout.unwrap_or(Duration::from_secs(10));
        let stream =
            velda_sock::connect::connect_tcp_u128(target_ip, target_port_be, connect_timeout)
                .await
                .map_err(GrpcOutcome::Io)?;
        let h2_cfg = config.to_http2_config();

        let client = if let Some((engine, sni)) = tls {
            let tls_fut = engine.connect(sni, stream);
            let tls_stream = match timeout {
                Some(to) => tokio::time::timeout(to, tls_fut)
                    .await
                    .map_err(|_| {
                        GrpcOutcome::Io(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "Upstream gRPC TLS handshake timed out",
                        ))
                    })?
                    .map_err(|e| GrpcOutcome::Tls(e.to_string()))?,
                None => tls_fut.await.map_err(|e| GrpcOutcome::Tls(e.to_string()))?,
            };

            let alpn = tls_stream.get_ref().1.alpn_protocol();
            if alpn != Some(b"h2") {
                return Err(GrpcOutcome::Tls(format!(
                    "upstream negotiated ALPN {:?}, strictly expected \"h2\"",
                    alpn.map(String::from_utf8_lossy)
                )));
            }

            handshake_h2(
                tls_stream,
                &h2_cfg,
                timeout,
                driver_runtime,
                "Upstream gRPC H2 handshake timed out",
            )
            .await?
        } else {
            handshake_h2(
                stream,
                &h2_cfg,
                timeout,
                driver_runtime,
                "Upstream gRPC cleartext H2 handshake timed out",
            )
            .await?
        };

        Ok(Self {
            client,
            target: Some((target_ip, target_port_be)),
        })
    }

    pub async fn handshake_stream<S>(
        stream: S,
        config: &GrpcConfig,
        timeout: Option<Duration>,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Self, GrpcOutcome>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let h2_cfg = config.to_http2_config();
        let client = handshake_h2(
            stream,
            &h2_cfg,
            timeout,
            driver_runtime,
            "Upstream gRPC stream handshake timed out",
        )
        .await?;

        Ok(Self {
            client,
            target: None,
        })
    }

    pub async fn open_stream(
        &self,
        method: impl Into<HttpMethod>,
        uri: Uri,
        headers: HeaderWorkspace,
        end_of_stream: bool,
    ) -> Result<(Http2ResponseFuture, Http2ClientSendStream), GrpcOutcome> {
        self.client
            .send_request(method.into(), uri, headers, end_of_stream)
            .await
            .map_err(GrpcOutcome::from_http2)
    }

    pub async fn open_stream_reusable(
        &self,
        method: impl Into<HttpMethod>,
        uri: &mut Uri,
        headers: &mut HeaderWorkspace,
        end_of_stream: bool,
    ) -> Result<(Http2ResponseFuture, Http2ClientSendStream), GrpcOutcome> {
        self.client
            .send_request_reusable(method.into(), uri, headers, end_of_stream)
            .await
            .map_err(GrpcOutcome::from_http2)
    }

    pub async fn invoke_client_request(
        &mut self,
        req: &super::request::GrpcClientRequest,
        config: &GrpcConfig,
    ) -> Result<super::response::GrpcClientResponse, GrpcOutcome> {
        let (method, uri, headers, end_of_stream) = req.encode_headers();
        let (response_future, mut send_stream) = self
            .open_stream(method, uri, headers, end_of_stream)
            .await?;

        if !req.body.is_empty() {
            send_stream
                .send_chunk(req.body.to_bytes(), true)
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        super::response::GrpcClientResponse::decode_from_future(
            response_future,
            config.max_message_size,
        )
        .await
    }

    pub async fn invoke_unary(
        &mut self,
        req: &L7Request,
        config: &GrpcConfig,
    ) -> Result<L7Response, GrpcOutcome> {
        let client_req = super::request::GrpcClientRequest::from_l7(req);
        let resp = self.invoke_client_request(&client_req, config).await?;
        Ok(resp.into_l7())
    }
}
