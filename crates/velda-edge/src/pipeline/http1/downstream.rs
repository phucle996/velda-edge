//! Layer 7 HTTP/1.1 Downstream Ingress Connection Engine.
//!
//! ```text
//!  accept(TCP / TLS ALPN "http/1.1") -> run_http1_loop<IO>()
//!    ├─ [Hot Keep-Alive Loop]
//!    │     next_request_head().await -> Router -> PreRoute/PreUpstream Plugins
//!    │       ├─ [Hot Pipe]  BufferedH1H1::serve().await (inline, 0 Box)
//!    │       └─ [Alt Pipes] dispatch_alt_pipe() (Pin<Box<dyn Future>>, #[inline(never)]):
//!    │                        H1 Streaming/Duplex, H1->H2, H1->H3
//!    └─ [Cold Error / Short-Circuit / Close Paths] (Pin<Box<dyn Future>>, #[cold]):
//!          abort_early_reject(), finish_action_status(), finish_short_circuit_resp(),
//!          sleep_and_unwrap_action(), lingering_close_boxed()
//! ```

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::pipeline::X_REQUEST_ID;
use http::StatusCode;
use http::header::HeaderValue;
use tokio::io::{AsyncRead, AsyncWrite};
use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, PipeKind};
use velda_http1::config::Http1Config;
use velda_http1::outcome::Http1Outcome;
use velda_http1::server::connection::Http1ServerConnection;
use velda_http1::server::request::Http1BodyFraming;
use velda_http1::server::response::Http1ServerResponse;
use velda_http1::strategy::Http1PipeStrategy;
use velda_router::Http1RouteRequest;
use velda_sock::Connection;
use velda_tls::TlsServerEngine;

use super::pipe;
use crate::pipeline::DownstreamMeta;
use crate::runtime::SharedRuntime;
use crate::upstream::HttpUpstream;
use velda_http2::strategy::Http2PipeStrategy;
use velda_http3::strategy::Http3PipeStrategy;
use velda_observability::sampling::TelemetrySampling;
use velda_observability::{StreamCompletion, global_metrics};

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

struct EarlyErrorTelemetry<'a> {
    emit_telemetry: bool,
    request_id: u128,
    ingress_nanos: u64,
    override_duration_ns: Option<u64>,
    route_id: u16,
    upstream_id: u16,
    method: velda_core::HttpMethod,
    ua_family: velda_core::UaFamily,
    ua_os: velda_core::UaOs,
    ua_major_version: u16,
    headers_and_uri: Option<(&'a HeaderWorkspace, &'a http::Uri)>,
}

#[cold]
#[inline(never)]
fn abort_early_error<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    meta: &'a DownstreamMeta,
    status: StatusCode,
    internal_status: velda_core::InternalStatus,
    tel: EarlyErrorTelemetry<'a>,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        let (url_len, url_bytes) = if tel.emit_telemetry
            && let Some((headers, uri)) = tel.headers_and_uri
        {
            let host = velda_http1::server::header::extract_host(headers, uri);
            let pq = uri
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or(uri.path());
            velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
        } else {
            (0, [0u8; 184])
        };

        conn.close_requested = true;
        let _ = conn.send_early_error(status).await;
        let duration_ns = tel.override_duration_ns.unwrap_or_else(|| {
            velda_core::clock::now_unix_nanos().saturating_sub(tel.ingress_nanos)
        });
        global_metrics().record_early_completion(
            PipeKind::BufferedH1H1,
            StreamCompletion::new(internal_status, 0, conn.last_bytes_tx, duration_ns, 0),
        );
        if tel.emit_telemetry {
            velda_observability::global_telemetry_store().emit_cold(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(tel.request_id),
                    ingress_time_nanos: tel.ingress_nanos,
                    duration_ns,
                    peer_ip: meta.peer_ip,
                    bytes_tx: conn.last_bytes_tx.min(u32::MAX as u64) as u32,
                    route_id: tel.route_id,
                    upstream_id: tel.upstream_id,
                    pipe: velda_core::PipeKind::BufferedH1H1,
                    internal_status,
                    method: tel.method,
                    ua_major_version: tel.ua_major_version,
                    ua_family: tel.ua_family,
                    ua_os: tel.ua_os,
                    url_len,
                    url_bytes,
                    ..Default::default()
                },
            );
        }
        conn.lingering_close().await;
    })
}

#[cold]
#[inline(never)]
fn sleep_and_unwrap_action(
    duration: std::time::Duration,
    and_then: Box<Action>,
) -> Pin<Box<dyn Future<Output = Action> + Send>> {
    Box::pin(async move {
        tokio::time::sleep(duration).await;
        *and_then
    })
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn finish_action_status<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    meta: &'a DownstreamMeta,
    framing: Http1BodyFraming,
    l7_req: L7Request,
    internal_status: velda_core::InternalStatus,
    emit_telemetry: bool,
    request_id: u128,
    ingress_nanos: u64,
    route_id: u16,
    log_method: velda_core::HttpMethod,
    ua_family: velda_core::UaFamily,
    ua_os: velda_core::UaOs,
    ua_major_version: u16,
) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        let (url_len, url_bytes) = if emit_telemetry {
            let host = velda_http1::server::header::extract_host(&l7_req.headers, &l7_req.uri);
            let pq = l7_req
                .uri
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or(l7_req.uri.path());
            velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
        } else {
            (0, [0u8; 184])
        };
        let peer_ip = l7_req.state.client_ip;
        let resp =
            velda_http1::server::early_response::status_response(internal_status, l7_req.headers);
        let mut server_resp = Http1ServerResponse::from_l7_response(resp);
        meta.inject_response_headers(&mut server_resp.headers);
        let keep_open = framing == Http1BodyFraming::Empty && !conn.close_requested;
        if !keep_open {
            conn.close_requested = true;
        }
        let _ = conn.send_response(&server_resp).await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH1H1,
            StreamCompletion::new(internal_status, 0, conn.last_bytes_tx, duration_ns, 0),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit_cold(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip,
                    bytes_tx: conn.last_bytes_tx.min(u32::MAX as u64) as u32,
                    route_id,
                    pipe: velda_core::PipeKind::BufferedH1H1,
                    internal_status,
                    method: log_method,
                    ua_major_version,
                    ua_family,
                    ua_os,
                    url_len,
                    url_bytes,
                    ..Default::default()
                },
            );
        }
        if !keep_open {
            conn.lingering_close().await;
        }
        keep_open
    })
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn finish_short_circuit_resp<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    meta: &'a DownstreamMeta,
    framing: Http1BodyFraming,
    l7_req: L7Request,
    mut resp: L7Response,
    req_id_header: HeaderValue,
    plan: &'a velda_plugin::RoutePluginPlan,
    emit_telemetry: bool,
    request_id: u128,
    ingress_nanos: u64,
    route_id: u16,
    log_method: velda_core::HttpMethod,
    ua_family: velda_core::UaFamily,
    ua_os: velda_core::UaOs,
    ua_major_version: u16,
) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        resp.headers.set_request_id(req_id_header);
        if resp.headers.get(http::header::CACHE_CONTROL).is_none() {
            resp.headers.insert(
                http::header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            );
        }
        if let Some(post_hooks) = &plan.post_response_hooks {
            velda_plugin::run_post_response_plugins(
                post_hooks,
                &l7_req.state,
                &l7_req.headers,
                &mut resp,
            );
        }
        let mut server_resp = Http1ServerResponse::from_l7_response(resp);
        meta.inject_response_headers(&mut server_resp.headers);
        let internal_status = crate::pipeline::internal_status_from_http(server_resp.status);
        let keep_open = framing == Http1BodyFraming::Empty && !conn.close_requested;
        if !keep_open {
            conn.close_requested = true;
        }
        let _ = conn.send_response(&server_resp).await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH1H1,
            StreamCompletion::new(internal_status, 0, conn.last_bytes_tx, duration_ns, 0),
        );
        if emit_telemetry {
            let host = velda_http1::server::header::extract_host(&l7_req.headers, &l7_req.uri);
            let pq = l7_req
                .uri
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or(l7_req.uri.path());
            let (url_len, url_bytes) =
                velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq);
            velda_observability::global_telemetry_store().emit_cold(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: l7_req.state.client_ip,
                    bytes_tx: conn.last_bytes_tx.min(u32::MAX as u64) as u32,
                    route_id,
                    pipe: velda_core::PipeKind::BufferedH1H1,
                    internal_status,
                    method: log_method,
                    ua_major_version,
                    ua_family,
                    ua_os,
                    url_len,
                    url_bytes,
                    ..Default::default()
                },
            );
        }
        if !keep_open {
            conn.lingering_close().await;
        }
        keep_open
    })
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn dispatch_alt_pipe<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
    req_head: velda_http1::server::request::Http1ServerRequestHead,
    framing: Http1BodyFraming,
    upstream_target: &'a HttpUpstream,
    is_chunked: bool,
    is_sse: bool,
    meta: &'a DownstreamMeta,
    req_state: &'a velda_core::RequestState,
    plan: &'a velda_plugin::RoutePluginPlan,
) -> BoxFuture<'a, (Result<(), Http1Outcome>, PipeKind)>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        match upstream_target {
            HttpUpstream::Http1(upstream) => {
                match upstream.strategy.effective(is_chunked, is_sse) {
                    Http1PipeStrategy::Buffered => {
                        const PIPE: PipeKind = PipeKind::BufferedH1H1;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::buffered_h1_h1::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http1PipeStrategy::ServerStream => {
                        const PIPE: PipeKind = PipeKind::ServerStreamH1H1;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::server_stream_h1_h1::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http1PipeStrategy::ClientStream => {
                        const PIPE: PipeKind = PipeKind::ClientStreamH1H1;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::client_stream_h1_h1::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http1PipeStrategy::Duplex => {
                        const PIPE: PipeKind = PipeKind::DuplexH1H1;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::duplex_h1_h1::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                }
            }
            HttpUpstream::Http2(upstream) => {
                match upstream.strategy.effective(is_chunked, is_sse) {
                    Http2PipeStrategy::Buffered => {
                        const PIPE: PipeKind = PipeKind::BufferedH1H2;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::buffered_h1_h2::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http2PipeStrategy::ServerStream => {
                        const PIPE: PipeKind = PipeKind::ServerStreamH1H2;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::server_stream_h1_h2::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http2PipeStrategy::ClientStream => {
                        const PIPE: PipeKind = PipeKind::ClientStreamH1H2;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::client_stream_h1_h2::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http2PipeStrategy::Duplex => {
                        const PIPE: PipeKind = PipeKind::DuplexH1H2;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::duplex_h1_h2::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                }
            }
            HttpUpstream::Http3(upstream) => {
                match upstream.strategy.effective(is_chunked, is_sse) {
                    Http3PipeStrategy::Buffered => {
                        const PIPE: PipeKind = PipeKind::BufferedH1H3;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::buffered_h1_h3::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http3PipeStrategy::ServerStream => {
                        const PIPE: PipeKind = PipeKind::ServerStreamH1H3;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::server_stream_h1_h3::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http3PipeStrategy::ClientStream => {
                        const PIPE: PipeKind = PipeKind::ClientStreamH1H3;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::client_stream_h1_h3::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                    Http3PipeStrategy::Duplex => {
                        const PIPE: PipeKind = PipeKind::DuplexH1H3;
                        global_metrics().record_stream_start(PIPE);
                        (
                            pipe::duplex_h1_h3::serve(
                                conn, req_head, framing, upstream, meta, req_state, plan,
                            )
                            .await,
                            PIPE,
                        )
                    }
                }
            }
        }
    })
}

#[cold]
#[inline(never)]
fn send_bad_gateway_cold<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        let _ = conn.send_early_error(StatusCode::BAD_GATEWAY).await;
    })
}

#[cold]
#[inline(never)]
fn lingering_close_boxed<'a, IO>(
    conn: &'a mut Http1ServerConnection<IO>,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    Box::pin(async move {
        conn.lingering_close().await;
    })
}

/// Listener configuration bundle passed into [`handle_http1_stream`].
#[derive(Clone)]
pub struct Http1IngressConfig {
    pub config: Http1Config,
    pub tls_enabled: bool,
    pub streaming: velda_core::StreamingMode,
    pub alt_svc: Option<http::HeaderValue>,
    pub sampling: TelemetrySampling,
}

/// Asynchronous stream worker dispatching incoming HTTP/1.1 connections.
///
/// Inspects the pre-compiled listener metadata to determine whether downstream
/// TLS termination is active. If TLS is required, negotiates the handshake, validates
/// ALPN against "http/1.1", and passes the encrypted stream to the HTTP/1.1 loop.
pub async fn handle_http1_stream(
    connection: Connection,
    listener_id: Arc<str>,
    ingress: Http1IngressConfig,
    runtime: SharedRuntime,
) {
    let Http1IngressConfig {
        config,
        tls_enabled,
        streaming,
        alt_svc,
        sampling,
    } = ingress;
    let rt = runtime.load();
    let peer = velda_sock::raw_to_socket_addr(connection.peer_ip, connection.peer_port_be);
    let local_addr = velda_sock::raw_to_socket_addr(connection.local_ip, connection.local_port_be);
    let _conn_guard = crate::pipeline::ConnMetricGuard::enter();

    if tls_enabled {
        let Some(tls_server) = rt.tls_server.as_ref() else {
            tracing::error!(
                listener = %listener_id,
                peer = %peer,
                "TLS required for listener, but no TLS server engine is compiled; dropping connection"
            );
            global_metrics().global().tls_handshake_error();
            return;
        };

        match tls_server.accept(connection).await {
            Ok(velda_tls::AcceptedTlsStream {
                stream: tls_stream,
                ja4,
                tls_traits,
            }) => {
                // RFC 9112 Section 2: Dedicated HTTP/1.1 over TLS listener strictly requires ALPN "http/1.1".
                let alpn = TlsServerEngine::extract_alpn(&tls_stream);

                if alpn.as_deref() != Some("http/1.1") {
                    tracing::warn!(
                        listener = %listener_id,
                        peer = %peer,
                        expected = "http/1.1",
                        actual = ?alpn,
                        "Dropping connection: HTTP/1.1 over TLS strictly requires ALPN 'http/1.1'"
                    );
                    global_metrics().global().tls_handshake_error();
                    return;
                }
                global_metrics().global().tls_handshake_success();

                tracing::debug!(
                    listener = %listener_id,
                    peer = %peer,
                    alpn = ?alpn,
                    "Downstream TLS handshake succeeded for HTTP/1.1"
                );

                let meta = DownstreamMeta::new(
                    listener_id,
                    peer,
                    local_addr,
                    true,
                    alt_svc,
                    &rt.buffer_pool,
                )
                .with_tls_signals(ja4, tls_traits);
                run_http1_loop(tls_stream, meta, streaming, config, sampling, runtime).await;
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    listener = %listener_id,
                    peer = %peer,
                    "Downstream TLS handshake failed"
                );
                global_metrics().global().tls_handshake_error();
            }
        }
    } else {
        let meta = DownstreamMeta::new(
            listener_id,
            peer,
            local_addr,
            false,
            alt_svc,
            &rt.buffer_pool,
        );
        run_http1_loop(connection, meta, streaming, config, sampling, runtime).await;
    }
}

/// Core HTTP/1.1 downstream request-response loop decoupled from transport layer.
pub async fn run_http1_loop<IO>(
    stream: IO,
    meta: DownstreamMeta,
    streaming: velda_core::StreamingMode,
    config: Http1Config,
    sampling: TelemetrySampling,
    runtime: SharedRuntime,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut conn = Http1ServerConnection::new(stream, config);
    conn.alt_svc = meta.alt_svc_header.clone();
    let mut requests_served: u32 = 0;

    loop {
        conn.last_status = 0;
        conn.last_bytes_rx = 0;
        conn.last_bytes_tx = 0;
        conn.last_upstream_ip = 0;
        conn.last_upstream_port_be = 0;

        // Phase 1: decode request head + 1-pass authoritative proxy header pre-seeding
        let enrich = velda_http1::simd::H1IngressEnrich {
            client_ip: &meta.client_ip_header,
            listener_port: &meta.listener_port_header,
            is_tls: meta.is_tls,
        };
        let (req_head, framing) = match conn.next_request_head(Some(enrich)).await {
            Ok(Some(parts)) => parts,
            Ok(None) => break,
            Err(Http1Outcome::Timeout) => {
                tracing::debug!(
                    listener = %meta.listener_id,
                    timeout_ms = config.header_read_timeout_ms,
                    "HTTP/1.1 request head read timed out (Slowloris protection)"
                );
                let ingress_nanos = velda_core::clock::now_unix_nanos();
                let (req_id, req_id_header) =
                    velda_core::request_id::next_request_id(ingress_nanos);
                conn.current_request_id = Some(req_id_header);
                abort_early_error(
                    &mut conn,
                    &meta,
                    StatusCode::REQUEST_TIMEOUT,
                    velda_core::InternalStatus::RequestTimeout,
                    EarlyErrorTelemetry {
                        emit_telemetry: sampling.should_sample(),
                        request_id: req_id,
                        ingress_nanos,
                        override_duration_ns: Some(
                            config.header_read_timeout_ms.saturating_mul(1_000_000),
                        ),
                        route_id: 0,
                        upstream_id: 0,
                        method: velda_core::HttpMethod::Unknown,
                        ua_family: velda_core::UaFamily::None,
                        ua_os: velda_core::UaOs::Unknown,
                        ua_major_version: 0,
                        headers_and_uri: None,
                    },
                )
                .await;
                break;
            }
            Err(e) => {
                tracing::debug!(error = %e, "HTTP/1.1 request head decode error");
                let (status, internal_status) = match e {
                    Http1Outcome::HeaderTooLarge(_) | Http1Outcome::TooManyHeaders(_) => (
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        velda_core::InternalStatus::HeaderFieldsTooLarge,
                    ),
                    Http1Outcome::PayloadTooLarge(_) => (
                        StatusCode::PAYLOAD_TOO_LARGE,
                        velda_core::InternalStatus::PayloadTooLarge,
                    ),
                    _ => (
                        StatusCode::BAD_REQUEST,
                        velda_core::InternalStatus::BadRequest,
                    ),
                };
                let ingress_nanos = velda_core::clock::now_unix_nanos();
                let (req_id, req_id_header) =
                    velda_core::request_id::next_request_id(ingress_nanos);
                conn.current_request_id = Some(req_id_header);
                abort_early_error(
                    &mut conn,
                    &meta,
                    status,
                    internal_status,
                    EarlyErrorTelemetry {
                        emit_telemetry: sampling.should_sample(),
                        request_id: req_id,
                        ingress_nanos,
                        override_duration_ns: None,
                        route_id: 0,
                        upstream_id: 0,
                        method: velda_core::HttpMethod::Unknown,
                        ua_family: velda_core::UaFamily::None,
                        ua_os: velda_core::UaOs::Unknown,
                        ua_major_version: 0,
                        headers_and_uri: None,
                    },
                )
                .await;
                break;
            }
        };

        requests_served += 1;
        let reach_max_keepalive = requests_served >= config.max_keepalive_requests;
        if reach_max_keepalive {
            conn.close_requested = true;
        }
        let rt = runtime.load();
        let ingress_nanos = velda_core::clock::now_unix_nanos();

        // [INGRESS W3C REQUEST ID GENERATION]
        // Authoritatively generate W3C Request ID from thread-local pool and append
        // directly (client-spoofed x-request-id was already dropped in 1-pass decode).
        let (request_id, req_id_header) = velda_core::request_id::next_request_id(ingress_nanos);
        conn.current_request_id = Some(req_id_header.clone());
        let mut req_head = req_head;
        req_head.headers.push_prehashed_bypass(
            velda_http1::simd::KEY_X_REQUEST_ID,
            X_REQUEST_ID,
            req_id_header.clone(),
        );
        req_head
            .headers
            .set_proto_mask_bits(velda_http1::simd::H1_BIT_X_REQUEST_ID);

        let emit_telemetry = sampling.should_sample();
        let log_method = velda_core::HttpMethod::from_bytes(req_head.method.as_str().as_bytes());
        let (ua_family, ua_os, ua_major_version) = if emit_telemetry
            && velda_http1::simd::h1_has_bit(
                req_head.headers.proto_mask(),
                velda_http1::simd::H1_BIT_USER_AGENT,
            ) {
            req_head
                .headers
                .get_prehashed(&velda_http1::simd::H1_KEY_USER_AGENT)
                .map(|v| velda_core::lut::classify_user_agent(v.as_bytes()))
                .unwrap_or((velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0))
        } else {
            (velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0)
        };

        // Enforce Ingress Streaming Policy:
        // If client sends chunked upload but listener has streaming.client disabled, reject immediately!
        if framing == Http1BodyFraming::Chunked && !streaming.client {
            tracing::warn!(
                listener = %meta.listener_id,
                "Rejecting chunked request: streaming upload is disabled on this listener"
            );
            abort_early_error(
                &mut conn,
                &meta,
                StatusCode::FORBIDDEN,
                velda_core::InternalStatus::Forbidden,
                EarlyErrorTelemetry {
                    emit_telemetry,
                    request_id,
                    ingress_nanos,
                    override_duration_ns: None,
                    route_id: 0,
                    upstream_id: 0,
                    method: log_method,
                    ua_family,
                    ua_os,
                    ua_major_version,
                    headers_and_uri: Some((&req_head.headers, &req_head.uri)),
                },
            )
            .await;
            break;
        }

        if let Err(e) = velda_http1::server::path::normalize_path(&mut req_head.uri) {
            tracing::warn!(
                listener = %meta.listener_id,
                error = %e,
                path = %req_head.uri.path(),
                "Rejecting HTTP/1.1 request with unsafe URI path"
            );
            abort_early_error(
                &mut conn,
                &meta,
                StatusCode::BAD_REQUEST,
                velda_core::InternalStatus::BadRequest,
                EarlyErrorTelemetry {
                    emit_telemetry,
                    request_id,
                    ingress_nanos,
                    override_duration_ns: None,
                    route_id: 0,
                    upstream_id: 0,
                    method: log_method,
                    ua_family,
                    ua_os,
                    ua_major_version,
                    headers_and_uri: Some((&req_head.headers, &req_head.uri)),
                },
            )
            .await;
            break;
        }

        // ========================================================================
        // [PHASE 3: Narrow Waist Router Lookup]
        // Zero-IO in-memory route matching: (listener_id, req_head) -> upstream_id
        // ========================================================================
        let mut http_req = Http1RouteRequest::new(req_head.uri.path());
        if let Some(h) = velda_http1::server::header::extract_host(&req_head.headers, &req_head.uri)
        {
            http_req = http_req.with_host(h);
        }
        http_req = http_req.with_method(req_head.method.as_str());

        let route = rt
            .router
            .http1_listener(velda_core::fnv1a_hash_32(&meta.listener_id))
            .and_then(|lr| lr.route(&http_req));
        let Some(route) = route else {
            tracing::debug!(
                listener = %meta.listener_id,
                path = %req_head.uri.path(),
                host = ?velda_http1::server::header::extract_host(&req_head.headers, &req_head.uri),
                method = %req_head.method,
                "No HTTP/1.1 route matched"
            );
            abort_early_error(
                &mut conn,
                &meta,
                StatusCode::NOT_FOUND,
                velda_core::InternalStatus::RouteNotFound,
                EarlyErrorTelemetry {
                    emit_telemetry,
                    request_id,
                    ingress_nanos,
                    override_duration_ns: None,
                    route_id: 0,
                    upstream_id: 0,
                    method: log_method,
                    ua_family,
                    ua_os,
                    ua_major_version,
                    headers_and_uri: Some((&req_head.headers, &req_head.uri)),
                },
            )
            .await;
            break;
        };

        let route_idx = route.id as usize;
        let default_upstream: u16 = rt.route_to_upstream.get(route_idx).copied().unwrap_or(0);
        let mut target_mask: u32 = velda_plugin::target_init(default_upstream);
        let mut target_upstream: u16 = default_upstream;
        let mut req_state = velda_core::RequestState::new(request_id)
            .with_ingress_time(ingress_nanos)
            .with_method(log_method);
        req_state.client_ip = meta.peer_ip;
        req_state.is_tls = meta.is_tls;
        req_state.ja4 = meta.ja4;
        req_state.tls_traits = meta.tls_traits;
        req_state.set_wire_traits(
            velda_core::bitfield::WIRE_PROTO_H1 << velda_core::bitfield::WIRE_PROTO_SHIFT,
        );
        req_state.set_route(route.id);
        req_state.set_upstream(target_upstream);

        let plan = rt.plugins.get_plan(route.id);
        if !plan.is_empty() {
            let mut short_circuit_resp = None;

            if plan.pre_route_hooks.is_some() || plan.pre_upstream_hooks.is_some() {
                // Optimization: Zero-clone move of method, uri, and headers into L7Request.
                let method = std::mem::replace(&mut req_head.method, http::Method::GET);
                let uri = std::mem::take(&mut req_head.uri);
                let headers = std::mem::take(&mut req_head.headers);
                let mut l7_req = L7Request::new(
                    method,
                    uri,
                    req_head.version,
                    headers,
                    velda_core::Body::Empty,
                );
                l7_req.ingress_time_nanos = ingress_nanos;
                l7_req.state = req_state.clone();

                if let Some(hooks) = &plan.pre_route_hooks {
                    let mut action = velda_plugin::run_pre_route_plugins(hooks, &mut l7_req);
                    while let Action::Delay { duration, and_then } = action {
                        action = sleep_and_unwrap_action(duration, and_then).await;
                    }

                    match action {
                        Action::Continue => {}
                        Action::Respond(resp) => {
                            short_circuit_resp = Some(resp);
                        }
                        Action::Status(internal_status) => {
                            let keep_open = finish_action_status(
                                &mut conn,
                                &meta,
                                framing,
                                l7_req,
                                internal_status,
                                emit_telemetry,
                                request_id,
                                ingress_nanos,
                                route.id,
                                log_method,
                                ua_family,
                                ua_os,
                                ua_major_version,
                            )
                            .await;
                            if keep_open {
                                continue;
                            } else {
                                break;
                            }
                        }
                        Action::Delay { .. } => unreachable!(),
                    }
                }

                if short_circuit_resp.is_none()
                    && let Some(hooks) = &plan.pre_upstream_hooks
                {
                    let mut action = velda_plugin::run_pre_upstream_plugins_async(
                        hooks,
                        &mut l7_req,
                        &mut target_mask,
                    )
                    .await;
                    target_upstream = velda_plugin::target_primary(target_mask)
                        .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID);
                    l7_req.state.set_upstream(target_upstream);
                    while let Action::Delay { duration, and_then } = action {
                        action = sleep_and_unwrap_action(duration, and_then).await;
                    }

                    match action {
                        Action::Continue => {}
                        Action::Respond(resp) => {
                            short_circuit_resp = Some(resp);
                        }
                        Action::Status(internal_status) => {
                            let keep_open = finish_action_status(
                                &mut conn,
                                &meta,
                                framing,
                                l7_req,
                                internal_status,
                                emit_telemetry,
                                request_id,
                                ingress_nanos,
                                route.id,
                                log_method,
                                ua_family,
                                ua_os,
                                ua_major_version,
                            )
                            .await;
                            if keep_open {
                                continue;
                            } else {
                                break;
                            }
                        }
                        Action::Delay { .. } => unreachable!(),
                    }
                }

                if let Some(resp) = short_circuit_resp {
                    let keep_open = finish_short_circuit_resp(
                        &mut conn,
                        &meta,
                        framing,
                        l7_req,
                        resp,
                        req_id_header.clone(),
                        plan,
                        emit_telemetry,
                        request_id,
                        ingress_nanos,
                        route.id,
                        log_method,
                        ua_family,
                        ua_os,
                        ua_major_version,
                    )
                    .await;
                    if keep_open {
                        continue;
                    } else {
                        break;
                    }
                }

                req_state = l7_req.state;
                req_head.headers = l7_req.headers;
                req_head.uri = l7_req.uri;
                req_head.method = l7_req.method;
            }
        }

        let (log_url_len, log_url_bytes) = if emit_telemetry {
            let host = velda_http1::server::header::extract_host(&req_head.headers, &req_head.uri);
            let pq = req_head
                .uri
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or(req_head.uri.path());
            velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
        } else {
            (0, [0u8; 184])
        };

        let Some(upstream_target) = rt.upstreams.http.get(target_upstream) else {
            tracing::error!(
                listener = %meta.listener_id,
                route = %route.id,
                upstream = %target_upstream,
                "No HTTP upstream configured"
            );
            abort_early_error(
                &mut conn,
                &meta,
                StatusCode::SERVICE_UNAVAILABLE,
                velda_core::InternalStatus::ServiceUnavailable,
                EarlyErrorTelemetry {
                    emit_telemetry,
                    request_id,
                    ingress_nanos,
                    override_duration_ns: None,
                    route_id: route.id,
                    upstream_id: target_upstream,
                    method: log_method,
                    ua_family,
                    ua_os,
                    ua_major_version,
                    headers_and_uri: Some((&req_head.headers, &req_head.uri)),
                },
            )
            .await;
            break;
        };

        // Resource Saturation Circuit Breaker (Overload Protection)
        let overload_lvl = rt.overload.level();
        if overload_lvl.is_shedding() {
            tracing::warn!(
                route = %route.id,
                upstream = %target_upstream,
                overload = ?overload_lvl,
                "Shedding HTTP/1.1 request due to memory saturation"
            );
            abort_early_error(
                &mut conn,
                &meta,
                StatusCode::TOO_MANY_REQUESTS,
                velda_core::InternalStatus::RateLimited,
                EarlyErrorTelemetry {
                    emit_telemetry,
                    request_id,
                    ingress_nanos,
                    override_duration_ns: None,
                    route_id: route.id,
                    upstream_id: target_upstream,
                    method: log_method,
                    ua_family,
                    ua_os,
                    ua_major_version,
                    headers_and_uri: Some((&req_head.headers, &req_head.uri)),
                },
            )
            .await;
            break;
        }

        // ========================================================================
        // [PHASE 5: Upstream Forwarding & Pipe Dispatch]
        // ========================================================================
        let is_chunked = framing == Http1BodyFraming::Chunked;
        let is_sse = velda_http1::simd::h1_has_bit(
            req_head.headers.proto_mask(),
            velda_http1::simd::H1_BIT_ACCEPT,
        ) && req_head
            .headers
            .get_prehashed(&velda_http1::simd::H1_KEY_ACCEPT)
            .is_some_and(|a| {
                a.as_bytes()
                    .windows(b"text/event-stream".len())
                    .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
            });
        if let Some(mirror_up) = velda_plugin::target_mirror(target_mask)
            .filter(|&m| m != target_upstream)
            .and_then(|m| rt.upstreams.http.get(m))
        {
            crate::pipeline::mirror::attach_h1_mirror(&mut conn, &req_head, framing, mirror_up);
        }

        let (pipe_result, pipe_kind) = match upstream_target.as_ref() {
            HttpUpstream::Http1(upstream)
                if upstream.strategy.effective(is_chunked, is_sse)
                    == Http1PipeStrategy::Buffered =>
            {
                const PIPE: PipeKind = PipeKind::BufferedH1H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::buffered_h1_h1::serve(
                        &mut conn, req_head, framing, upstream, &meta, &req_state, plan,
                    )
                    .await,
                    PIPE,
                )
            }
            _ => {
                dispatch_alt_pipe(
                    &mut conn,
                    req_head,
                    framing,
                    upstream_target.as_ref(),
                    is_chunked,
                    is_sse,
                    &meta,
                    &req_state,
                    plan,
                )
                .await
            }
        };

        if let Err(ref e) = pipe_result {
            tracing::warn!(
                error = %e,
                upstream = %target_upstream,
                "HTTP/1.1 upstream stream pipe failed"
            );
            conn.close_requested = true;
            if conn.last_status == 0 {
                send_bad_gateway_cold(&mut conn).await;
            }
        }

        let (upstream_ip, upstream_port) = if conn.last_upstream_ip != 0 {
            (
                if velda_core::lut::ip::is_v4_u128(conn.last_upstream_ip) {
                    (conn.last_upstream_ip & 0xFFFF_FFFF) as u32
                } else {
                    0
                },
                u16::from_be(conn.last_upstream_port_be),
            )
        } else {
            (0, 0)
        };
        let completion_reason = match &pipe_result {
            Ok(()) => velda_core::InternalStatus::Completed,
            Err(Http1Outcome::Timeout) => velda_core::InternalStatus::UpstreamTimeout,
            Err(_) => velda_core::InternalStatus::UpstreamError,
        };

        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_stream_completion(
            pipe_kind,
            StreamCompletion::new(
                completion_reason,
                conn.last_bytes_rx,
                conn.last_bytes_tx,
                duration_ns,
                0,
            ),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: meta.peer_ip,
                    bytes_rx: conn.last_bytes_rx.min(u32::MAX as u64) as u32,
                    bytes_tx: conn.last_bytes_tx.min(u32::MAX as u64) as u32,
                    upstream_ip,
                    upstream_port,
                    _cl0_pad: 0,
                    route_id: route.id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: pipe_kind,
                    internal_status: completion_reason,
                    method: log_method,
                    _reserved: 0,
                    ua_family,
                    ua_os,
                    url_len: log_url_len,
                    url_bytes: log_url_bytes,
                },
            );
        }

        if pipe_result.is_err() {
            lingering_close_boxed(&mut conn).await;
            break;
        }

        if reach_max_keepalive || conn.close_requested {
            tracing::debug!(
                listener = %meta.listener_id,
                requests_served,
                max = config.max_keepalive_requests,
                "Closing HTTP/1.1 connection (reached max keepalive requests or connection closed)"
            );
            lingering_close_boxed(&mut conn).await;
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::HeaderWorkspace;
    use velda_http1::server::request::Http1ServerRequestHead;

    #[test]
    fn test_enrich_forwarded_headers() {
        let mut headers = HeaderWorkspace::empty(8);
        headers.insert("x-forwarded-for", "203.0.113.195".parse().unwrap());
        headers.insert("x-real-ip", "203.0.113.195".parse().unwrap());
        headers.insert("x-forwarded-host", "evil.attacker.com".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        headers.insert(
            "forwarded",
            "for=203.0.113.195;proto=https".parse().unwrap(),
        );

        let peer_ip = velda_core::lut::ip::v4_to_u128(0xC000_020A);
        let local_ip = velda_core::lut::ip::v4_to_u128(0x0A00_0001);
        let local_port_be = 8080u16.to_be();

        let mut head = Http1ServerRequestHead::new(
            http::Method::GET,
            http::Uri::from_static("http://api.example.com/test"),
            http::Version::HTTP_11,
            headers,
        );
        velda_http1::server::header::enrich_headers(
            &mut head.headers,
            &head.uri,
            peer_ip,
            local_ip,
            local_port_be,
            false,
        );
        let headers = head.headers;

        assert_eq!(
            headers.get("x-forwarded-for").unwrap(),
            "203.0.113.195, 192.0.2.10"
        );
        assert_eq!(headers.get("x-real-ip").unwrap(), "192.0.2.10");
        assert_eq!(headers.get("x-forwarded-proto").unwrap(), "http");
        assert_eq!(headers.get("x-forwarded-port").unwrap(), "8080");
        assert_eq!(headers.get("x-forwarded-host").unwrap(), "api.example.com");
        assert_eq!(
            headers.get("forwarded").unwrap(),
            "for=192.0.2.10;proto=http;by=10.0.0.1;host=\"api.example.com\""
        );
    }

    #[test]
    fn test_stale_connection_detection() {
        assert!(Http1Outcome::ConnectionClosed.is_stale_connection());
        assert!(
            Http1Outcome::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "broken pipe"
            ))
            .is_stale_connection()
        );
        assert!(
            Http1Outcome::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "connection reset by peer"
            ))
            .is_stale_connection()
        );
        assert!(
            Http1Outcome::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected eof"
            ))
            .is_stale_connection()
        );

        assert!(!Http1Outcome::InvalidMethod("FOO".into()).is_stale_connection());
        assert!(!Http1Outcome::PayloadTooLarge(100).is_stale_connection());
    }

    #[test]
    fn test_h1_pipe_coverage() {
        let _ = pipe::buffered_h1_h1::serve::<tokio::io::DuplexStream>;
        let _ = pipe::server_stream_h1_h1::serve::<tokio::io::DuplexStream>;
        let _ = pipe::client_stream_h1_h1::serve::<tokio::io::DuplexStream>;
        let _ = pipe::duplex_h1_h1::serve::<tokio::io::DuplexStream>;

        let _ = pipe::buffered_h1_h2::serve::<tokio::io::DuplexStream>;
        let _ = pipe::server_stream_h1_h2::serve::<tokio::io::DuplexStream>;
        let _ = pipe::client_stream_h1_h2::serve::<tokio::io::DuplexStream>;
        let _ = pipe::duplex_h1_h2::serve::<tokio::io::DuplexStream>;

        let _ = pipe::buffered_h1_h3::serve::<tokio::io::DuplexStream>;
        let _ = pipe::server_stream_h1_h3::serve::<tokio::io::DuplexStream>;
        let _ = pipe::client_stream_h1_h3::serve::<tokio::io::DuplexStream>;
        let _ = pipe::duplex_h1_h3::serve::<tokio::io::DuplexStream>;
    }

    #[test]
    fn test_dynamic_strategy_resolution() {
        let strategy = Http1PipeStrategy::Duplex;

        // Standard REST request (neither chunked upload nor text/event-stream) -> Buffered
        assert_eq!(
            strategy.effective(false, false),
            Http1PipeStrategy::Buffered
        );

        // Client chunked upload on Duplex listener -> ClientStream
        assert_eq!(
            strategy.effective(true, false),
            Http1PipeStrategy::ClientStream
        );

        // Client SSE Accept header on Duplex listener -> ServerStream
        assert_eq!(
            strategy.effective(false, true),
            Http1PipeStrategy::ServerStream
        );

        // Both chunked upload and SSE -> Duplex
        assert_eq!(strategy.effective(true, true), Http1PipeStrategy::Duplex);
    }
}
