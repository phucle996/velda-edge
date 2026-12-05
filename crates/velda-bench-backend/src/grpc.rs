use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use velda_grpc::GrpcStatus;
use velda_grpc::config::GrpcConfig;
use velda_grpc::tcp::server::connection::GrpcServerConnection;

static ORDER_RESP: &[u8] =
    b"{\"order_id\":\"ord_real_azure_12345\",\"status\":\"CONFIRMED\",\"total_amount\":99.99}";
static PAYMENT_RESP: &[u8] =
    b"{\"payment_id\":\"pay_real_azure_99999\",\"status\":\"SUCCESS\",\"currency\":\"USD\"}";

async fn serve_conn<IO>(io: IO, cfg: &GrpcConfig)
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Ok(mut conn) = GrpcServerConnection::handshake(io, cfg).await else {
        return;
    };
    while let Ok(Some(mut server_stream)) = conn.accept().await {
        tokio::spawn(async move {
            let req_msg = server_stream
                .read_unary_message(10 * 1024 * 1024)
                .await
                .unwrap_or(None);

            let (status, body) = match server_stream.head.uri.path() {
                "/order.v1.OrderService/CreateOrder" => (GrpcStatus::Ok, Some(ORDER_RESP)),
                "/payment.v1.PaymentService/ProcessPayment" => (GrpcStatus::Ok, Some(PAYMENT_RESP)),
                "/test.UnaryService/EchoUnary" => (
                    GrpcStatus::Ok,
                    Some(req_msg.as_deref().unwrap_or(b"echo_empty")),
                ),
                _ => (GrpcStatus::Unimplemented, None),
            };
            let _ = server_stream
                .respond
                .send_unary_response(status, body, None)
                .await;
        });
    }
}

pub(crate) async fn run(
    h2c_addr: SocketAddr,
    tls_addr: Option<SocketAddr>,
    tls_config: Option<Arc<ServerConfig>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let grpc_config = Arc::new(GrpcConfig::default());

    let h2c_listener = TcpListener::bind(h2c_addr).await?;
    tracing::info!(addr = %h2c_addr, "gRPC Router (Cleartext H2C) listening");

    let h2c_cfg = grpc_config.clone();
    let h2c_task = async move {
        loop {
            let Ok((stream, _peer)) = h2c_listener.accept().await else {
                continue;
            };
            let _ = stream.set_nodelay(true);
            let cfg = h2c_cfg.clone();
            tokio::spawn(async move { serve_conn(stream, &cfg).await });
        }
    };

    let (Some(t_addr), Some(cfg)) = (tls_addr, tls_config) else {
        h2c_task.await;
        return Ok(());
    };

    let tls_listener = TcpListener::bind(t_addr).await?;
    let acceptor = TlsAcceptor::from(cfg);
    tracing::info!(addr = %t_addr, "gRPC Router (TLS H2) listening");

    let tls_task = async move {
        loop {
            let Ok((stream, _peer)) = tls_listener.accept().await else {
                continue;
            };
            let _ = stream.set_nodelay(true);
            let acceptor = acceptor.clone();
            let g_cfg = grpc_config.clone();
            tokio::spawn(async move {
                let Ok(tls_stream) = acceptor.accept(stream).await else {
                    return;
                };
                serve_conn(tls_stream, &g_cfg).await;
            });
        }
    };

    tokio::select! {
        _ = h2c_task => Ok(()),
        _ = tls_task => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::BytesMut;
    use http::{HeaderValue, Method, StatusCode, Uri, Version};
    use std::time::Duration;
    use velda_core::{Body, HeaderWorkspace, L7Request};
    use velda_grpc::frame::encode_grpc_frame;
    use velda_grpc::tcp::client::connector::GrpcUpstreamConnector;

    #[tokio::test]
    async fn unary_dispatch() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        tokio::spawn(async move {
            let _ = run(addr, None, None).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let cfg = GrpcConfig::default();
        let (ip, port_be) = match addr {
            SocketAddr::V4(v4) => (
                velda_core::lut::ip::v4_to_u128(v4.ip().to_bits()),
                v4.port().to_be(),
            ),
            SocketAddr::V6(v6) => (v6.ip().to_bits(), v6.port().to_be()),
        };
        let mut connector = GrpcUpstreamConnector::connect(ip, port_be, None, &cfg, None, None)
            .await
            .unwrap();

        let make_req = |uri: &'static str, payload: &[u8]| {
            let mut body = BytesMut::new();
            encode_grpc_frame(payload, false, &mut body);
            let mut headers = HeaderWorkspace::empty(4);
            headers.insert("content-type", HeaderValue::from_static("application/grpc"));
            headers.insert("te", HeaderValue::from_static("trailers"));
            L7Request::new(
                Method::POST,
                Uri::from_static(uri),
                Version::HTTP_2,
                headers,
                Body::Bytes(body.freeze()),
            )
        };

        let resp = connector
            .invoke_unary(
                &make_req(
                    "http://127.0.0.1/order.v1.OrderService/CreateOrder",
                    b"{\"order_id\":\"ord_123\"}",
                ),
                &cfg,
            )
            .await
            .unwrap();
        assert_eq!(resp.status, StatusCode::OK);
        assert_eq!(
            resp.headers.get("content-type").unwrap(),
            "application/grpc"
        );
        assert_eq!(resp.headers.get("grpc-status").unwrap(), "0");
        let Body::Bytes(body_bytes) = resp.body else {
            panic!("expected binary body");
        };
        let mut buf = BytesMut::from(&body_bytes[..]);
        let (_compressed, payload) = velda_grpc::frame::decode_grpc_frame(&mut buf)
            .unwrap()
            .unwrap();
        assert_eq!(&payload[..], ORDER_RESP);

        let resp = connector
            .invoke_unary(
                &make_req(
                    "http://127.0.0.1/unknown.UnknownService/UnknownMethod",
                    b"test",
                ),
                &cfg,
            )
            .await
            .unwrap();
        assert_eq!(resp.status, StatusCode::OK);
        assert_eq!(resp.headers.get("grpc-status").unwrap(), "12");
    }
}
