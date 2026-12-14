pub mod ai;
pub mod etp;
pub(crate) mod grpc;
pub mod http1;
pub(crate) mod http2;
pub(crate) mod http3;
pub mod l4;
mod mirror;
mod outcome;

use l4::tcp;
pub use l4::udp;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use velda_sock::{Connection, Datagram, UdpSocket};

pub(crate) use outcome::{
    ConnMetricGuard, DownstreamMeta, PipeOutcome, reason_from_grpc, reason_from_http,
};
pub(crate) use velda_core::memory::header::X_REQUEST_ID;

use crate::runtime::SharedRuntime;
use crate::runtime::pipeline::{TcpPipeline, UdpPipeline};

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(crate) type DedicatedTcpRunner =
    Arc<dyn Fn(Connection) -> BoxFuture<'static, ()> + Send + Sync>;

pub(crate) type DedicatedUdpRunner =
    Arc<dyn Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> BoxFuture<'static, ()> + Send + Sync>;

pub(crate) fn build_tcp_pipeline_runner(
    listener_id: &str,
    runtime: SharedRuntime,
) -> DedicatedTcpRunner {
    let lid: Arc<str> = Arc::from(listener_id);
    let pipeline = {
        let rt = runtime.load();
        rt.pipelines
            .tcp_pipeline(velda_core::fnv1a_hash_32(listener_id))
            .cloned()
    };

    match pipeline {
        Some(TcpPipeline::Http1 {
            config,
            tls_enabled,
            streaming,
            alt_svc,
            sampling,
        }) => {
            let lid = Arc::clone(&lid);
            let config = Arc::new(config);
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                let config = Arc::clone(&config);
                let alt_svc = alt_svc.clone();
                Box::pin(async move {
                    http1::downstream::handle_http1_stream(
                        connection,
                        lid,
                        http1::downstream::Http1IngressConfig {
                            config,
                            tls_enabled,
                            streaming,
                            alt_svc,
                            sampling,
                        },
                        rt,
                    )
                    .await;
                })
            })
        }
        Some(TcpPipeline::Http2 {
            config,
            tls_enabled,
            streaming: _,
            alt_svc,
            sampling,
        }) => {
            let lid = Arc::clone(&lid);
            let config = Arc::new(config);
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                let config = Arc::clone(&config);
                let alt_svc = alt_svc.clone();
                Box::pin(async move {
                    http2::handle_http2_stream(
                        connection,
                        lid,
                        config,
                        tls_enabled,
                        alt_svc,
                        sampling,
                        rt,
                    )
                    .await;
                })
            })
        }
        Some(TcpPipeline::HttpAuto {
            tls_enabled,
            streaming,
            http1_config,
            http2_config,
            alt_svc,
            sampling,
        }) => {
            let lid = Arc::clone(&lid);
            let auto_config = HttpAutoConfig {
                http1_config: Arc::new(http1_config),
                http2_config: Arc::new(http2_config),
                tls_enabled,
                streaming,
                alt_svc,
                sampling,
            };
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                let auto_config = auto_config.clone();
                Box::pin(async move {
                    handle_http_auto_stream(connection, lid, auto_config, rt).await;
                })
            })
        }
        Some(TcpPipeline::Grpc {
            config,
            tls_enabled,
            streaming: _,
            sampling,
        }) => {
            let lid = Arc::clone(&lid);
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                Box::pin(async move {
                    grpc::handle_grpc_tcp(connection, lid, config, tls_enabled, sampling, rt).await;
                })
            })
        }
        Some(TcpPipeline::Raw { config }) => {
            let lid = Arc::clone(&lid);
            Arc::new(move |connection: Connection| {
                let rt = runtime.load();
                let lid = Arc::clone(&lid);
                Box::pin(async move {
                    tcp::handle_l4_tcp(connection, lid, config, &rt).await;
                })
            })
        }
        Some(TcpPipeline::Etp {
            tls_enabled,
            config,
        }) => {
            let lid = Arc::clone(&lid);
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                Box::pin(async move {
                    etp::handle_l4_etp(connection, lid, tls_enabled, config, rt).await;
                })
            })
        }
        Some(TcpPipeline::Ai {
            tls_enabled,
            max_body_bytes,
            idle_timeout,
            http2_config,
        }) => {
            let lid = Arc::clone(&lid);
            let h2_cfg = Arc::new(http2_config);
            Arc::new(move |connection: Connection| {
                let rt = runtime.clone();
                let lid = Arc::clone(&lid);
                let h2_cfg = Arc::clone(&h2_cfg);
                Box::pin(async move {
                    ai::handle_ai_tcp(
                        connection,
                        lid,
                        tls_enabled,
                        max_body_bytes,
                        idle_timeout,
                        h2_cfg,
                        rt,
                    )
                    .await;
                })
            })
        }
        None => {
            let lid = Arc::clone(&lid);
            Arc::new(move |connection: Connection| {
                let peer = velda_sock::format_raw_addr(connection.peer_ip, connection.peer_port_be);
                tracing::warn!(
                    listener = %lid,
                    peer = %peer,
                    "Unregistered TCP listener dropped (Fail-Closed)"
                );
                Box::pin(async move {})
            })
        }
    }
}

pub(crate) fn build_udp_pipeline_runner(
    listener_id: &str,
    runtime: SharedRuntime,
) -> DedicatedUdpRunner {
    let lid: Arc<str> = Arc::from(listener_id);
    let pipeline = {
        let rt = runtime.load();
        rt.pipelines
            .udp_pipeline(velda_core::fnv1a_hash_32(listener_id))
            .cloned()
    };

    match pipeline {
        Some(UdpPipeline::Http3 {
            config, sampling, ..
        }) => {
            let lid = Arc::clone(&lid);
            let workers = http3::get_or_init_h3_workers(&lid, &runtime);
            Arc::new(
                move |_id: Arc<str>, socket: Arc<UdpSocket>, datagram: Datagram| {
                    let rt = runtime.clone();
                    let lid = Arc::clone(&lid);
                    let workers = workers.clone();
                    Box::pin(async move {
                        http3::handle_http3_udp(
                            lid,
                            socket,
                            datagram,
                            config,
                            sampling,
                            &rt,
                            workers.as_ref(),
                        )
                        .await;
                    })
                },
            )
        }
        Some(UdpPipeline::Grpc {
            config, sampling, ..
        }) => {
            let lid = Arc::clone(&lid);
            Arc::new(
                move |_id: Arc<str>, socket: Arc<UdpSocket>, datagram: Datagram| {
                    let rt = runtime.clone();
                    let lid = Arc::clone(&lid);
                    Box::pin(async move {
                        grpc::handle_grpc_udp(lid, socket, datagram, config, sampling, &rt).await;
                    })
                },
            )
        }
        Some(UdpPipeline::Raw { config }) => {
            let lid = Arc::clone(&lid);
            Arc::new(
                move |_id: Arc<str>, socket: Arc<UdpSocket>, datagram: Datagram| {
                    let rt = runtime.clone();
                    let lid = Arc::clone(&lid);
                    Box::pin(async move {
                        let rt_guard = rt.load();
                        udp::handle_l4_udp(lid, socket, datagram, config, &rt_guard).await;
                    })
                },
            )
        }
        Some(UdpPipeline::Ai { max_body_bytes, .. }) => {
            let lid = Arc::clone(&lid);
            let workers = http3::get_or_init_h3_workers(&lid, &runtime);
            Arc::new(
                move |_id: Arc<str>, socket: Arc<UdpSocket>, datagram: Datagram| {
                    let rt = runtime.clone();
                    let lid = Arc::clone(&lid);
                    let workers = workers.clone();
                    Box::pin(async move {
                        ai::handle_ai_http3_udp(
                            lid,
                            socket,
                            datagram,
                            max_body_bytes,
                            &rt,
                            workers.as_ref(),
                        )
                        .await;
                    })
                },
            )
        }
        None => {
            let lid = Arc::clone(&lid);
            Arc::new(
                move |_id: Arc<str>, _socket: Arc<UdpSocket>, datagram: Datagram| {
                    let peer = velda_sock::format_raw_addr(datagram.peer_ip, datagram.peer_port_be);
                    tracing::warn!(
                        listener = %lid,
                        peer = %peer,
                        "Unregistered UDP listener datagram dropped (Fail-Closed)"
                    );
                    Box::pin(async move {})
                },
            )
        }
    }
}

#[derive(Clone)]
struct HttpAutoConfig {
    http1_config: Arc<velda_http1::config::Http1Config>,
    http2_config: Arc<velda_http2::config::Http2Config>,
    tls_enabled: bool,
    streaming: velda_core::StreamingMode,
    alt_svc: Option<http::HeaderValue>,
    sampling: velda_observability::sampling::TelemetrySampling,
}

async fn handle_http_auto_stream(
    connection: Connection,
    listener_id: Arc<str>,
    config: HttpAutoConfig,
    runtime: SharedRuntime,
) {
    if !config.tls_enabled {
        http1::downstream::handle_http1_stream(
            connection,
            listener_id,
            http1::downstream::Http1IngressConfig {
                config: config.http1_config,
                tls_enabled: false,
                streaming: config.streaming,
                alt_svc: config.alt_svc,
                sampling: config.sampling,
            },
            runtime,
        )
        .await;
        return;
    }

    let _conn_guard = ConnMetricGuard::enter();
    let rt = runtime.load();
    let peer = velda_sock::raw_to_socket_addr(connection.peer_ip, connection.peer_port_be);
    let local_addr = velda_sock::raw_to_socket_addr(connection.local_ip, connection.local_port_be);

    let Some(tls_server) = rt.tls_server.as_ref() else {
        tracing::error!(
            listener = %listener_id,
            peer = %peer,
            "TLS required for HTTP family listener, but no TLS server engine is compiled; dropping connection"
        );
        return;
    };

    let velda_tls::AcceptedTlsStream {
        stream: tls_stream,
        ja4,
        tls_traits,
    } = match tls_server.accept(connection).await {
        Ok(accepted) => accepted,
        Err(e) => {
            velda_observability::global_metrics()
                .global()
                .tls_handshake_error();
            tracing::debug!(
                listener = %listener_id,
                peer = %peer,
                error = %e,
                "Downstream TLS handshake failed for HTTP family"
            );
            return;
        }
    };

    velda_observability::global_metrics()
        .global()
        .tls_handshake_success();
    let alpn = velda_tls::TlsServerEngine::extract_alpn(&tls_stream);
    tracing::debug!(
        listener = %listener_id,
        peer = %peer,
        alpn = ?alpn,
        "Downstream TLS handshake succeeded for HTTP family"
    );

    let meta = DownstreamMeta::new(
        listener_id,
        peer,
        local_addr,
        true,
        config.alt_svc,
        &rt.memory_arena,
        rt.io_owner,
    )
    .with_tls_signals(ja4, tls_traits);

    match alpn.as_deref() {
        Some("h2") => {
            http2::run_http2_loop(
                tls_stream,
                meta,
                config.http2_config,
                config.sampling,
                runtime,
            )
            .await;
        }
        None | Some("http/1.1") => {
            http1::downstream::run_http1_loop(
                tls_stream,
                meta,
                config.streaming,
                config.http1_config,
                config.sampling,
                runtime,
            )
            .await;
        }
        other_alpn => {
            tracing::warn!(
                listener = %meta.listener_id,
                peer = %peer,
                actual = ?other_alpn,
                "Dropping connection: ALPN negotiated outside the HTTP protocol family or missing"
            );
        }
    }
}
