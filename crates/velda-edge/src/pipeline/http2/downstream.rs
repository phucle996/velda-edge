use std::sync::Arc;

use http::StatusCode;
use http::header::HeaderValue;
use tokio::io::{AsyncRead, AsyncWrite};
use velda_core::{Action, L7Request, PipeKind};
use velda_http1::strategy::Http1PipeStrategy;
use velda_http2::config::Http2Config;
use velda_http2::outcome::Http2Outcome;
use velda_http2::server::connection::Http2ServerConnection;
use velda_http2::server::request::{Http2ServerRequestHead, Http2StreamReceiver};
use velda_http2::server::response::Http2Responder;
use velda_http2::strategy::Http2PipeStrategy;
use velda_http3::strategy::Http3PipeStrategy;
use velda_observability::sampling::TelemetrySampling;
use velda_observability::{StreamCompletion, global_metrics};
use velda_plugin::RoutePluginPlan;
use velda_router::Http2RouteRequest;
use velda_sock::Connection;
use velda_tls::TlsServerEngine;

use super::pipe;
use crate::pipeline::DownstreamMeta;
use crate::runtime::SharedRuntime;
use crate::upstream::HttpUpstream;

pub(crate) async fn handle_http2_stream(
    connection: Connection,
    listener_id: Arc<str>,
    config: Arc<Http2Config>,
    tls_enabled: bool,
    alt_svc: Option<http::HeaderValue>,
    sampling: TelemetrySampling,
    runtime: SharedRuntime,
) {
    let _conn_guard = crate::pipeline::ConnMetricGuard::enter();
    let rt = runtime.load();
    let peer = velda_sock::raw_to_socket_addr(connection.peer_ip, connection.peer_port_be);
    let local_addr = velda_sock::raw_to_socket_addr(connection.local_ip, connection.local_port_be);

    if tls_enabled {
        let Some(tls_server) = rt.tls_server.as_ref() else {
            global_metrics().global().tls_handshake_error();
            tracing::error!(
                listener = %listener_id,
                peer = %peer,
                "TLS required for listener, but no TLS server engine is compiled; dropping connection"
            );
            return;
        };

        match tls_server.accept(connection).await {
            Ok(velda_tls::AcceptedTlsStream {
                stream: tls_stream,
                ja4,
                tls_traits,
            }) => {
                let alpn = TlsServerEngine::extract_alpn(&tls_stream);

                if alpn.as_deref() != Some("h2") {
                    global_metrics().global().tls_handshake_error();
                    tracing::warn!(
                        listener = %listener_id,
                        peer = %peer,
                        expected = "h2",
                        actual = ?alpn,
                        "Dropping connection: HTTP/2 over TLS strictly requires ALPN 'h2'"
                    );
                    return;
                }

                global_metrics().global().tls_handshake_success();
                tracing::debug!(
                    listener = %listener_id,
                    peer = %peer,
                    alpn = ?alpn,
                    "Downstream TLS handshake succeeded for HTTP/2"
                );

                let meta = DownstreamMeta::new(
                    listener_id,
                    peer,
                    local_addr,
                    true,
                    alt_svc,
                    &rt.memory_arena,
                    rt.io_owner,
                )
                .with_tls_signals(ja4, tls_traits);
                run_http2_loop(tls_stream, meta, config, sampling, runtime).await;
            }
            Err(e) => {
                global_metrics().global().tls_handshake_error();
                tracing::warn!(
                    error = %e,
                    listener = %listener_id,
                    peer = %peer,
                    "Downstream TLS handshake failed"
                );
            }
        }
    } else {
        let meta = DownstreamMeta::new(
            listener_id,
            peer,
            local_addr,
            false,
            alt_svc,
            &rt.memory_arena,
            rt.io_owner,
        );
        run_http2_loop(connection, meta, config, sampling, runtime).await;
    }
}

pub(crate) async fn run_http2_loop<IO>(
    stream: IO,
    meta: DownstreamMeta,
    config: Arc<Http2Config>,
    sampling: TelemetrySampling,
    runtime: SharedRuntime,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let timeout_duration = std::time::Duration::from_millis(config.idle_timeout_ms);
    let mut consecutive_not_founds: u32 = 0;
    const MAX_CONSECUTIVE_NOT_FOUNDS: u32 = 100;

    let conn_start_sec = velda_core::clock::coarse_sec();
    let mut requests_served: u32 = 0;
    let mut is_draining = false;

    let meta = Arc::new(meta);

    let forwarding = velda_http2::proto::hpack::H2ForwardingAddrs {
        peer_ip: meta.peer_ip,
        local_ip: meta.local_ip,
        local_port_be: meta.local_port_be,
        is_tls: meta.is_tls,
    };

    match Http2ServerConnection::handshake_with_forwarding(stream, Arc::clone(&config), forwarding)
        .await
    {
        Ok(mut conn) => loop {
            let accept_result = if let Some(res) = conn.try_accept_streaming_request() {
                Ok(res)
            } else {
                tokio::time::timeout(timeout_duration, conn.accept_streaming_request()).await
            };
            match accept_result {
                Ok(Ok(Some((mut req_head, receiver, mut responder)))) => {
                    requests_served = requests_served.saturating_add(1);

                    if !is_draining {
                        let requests_exceeded = config.max_requests_per_connection > 0
                            && requests_served >= config.max_requests_per_connection;

                        let time_exceeded = (requests_served & 0x7F == 0)
                            && config.max_connection_duration_secs > 0
                            && velda_core::clock::coarse_sec().saturating_sub(conn_start_sec)
                                >= config.max_connection_duration_secs as u64;

                        if requests_exceeded || time_exceeded {
                            is_draining = true;
                            tracing::info!(
                                listener = %meta.listener_id,
                                peer_ip = %meta.peer_ip,
                                peer_port = u16::from_be(meta.peer_port_be),
                                requests_served,
                                "Initiating graceful HTTP/2 connection drain via GOAWAY"
                            );
                            conn.graceful_shutdown();
                        }
                    }

                    let ingress_nanos = if req_head.ingress_time_nanos > 0 {
                        req_head.ingress_time_nanos
                    } else {
                        velda_core::clock::now_unix_nanos()
                    };
                    let request_id = if req_head.request_id != 0 {
                        req_head.request_id
                    } else {
                        velda_core::request_id::next_request_id(ingress_nanos).0
                    };
                    if velda_http2::headers::h2_has_bit(
                        req_head.headers.proto_mask(),
                        velda_http2::headers::H2_BIT_X_REQUEST_ID,
                    ) && let Some(hdr) = req_head
                        .headers
                        .get_prehashed(&velda_http2::headers::H2_KEY_X_REQUEST_ID)
                        .cloned()
                    {
                        responder.request_id = Some(hdr);
                    }
                    let emit_telemetry = sampling.should_sample();

                    let raw_uri_before_norm = if req_head
                        .uri
                        .path()
                        .as_bytes()
                        .windows(2)
                        .any(|w| w == b"..")
                    {
                        Some(req_head.uri.clone())
                    } else {
                        None
                    };

                    if let Err(e) = velda_http2::server::path::normalize_path(&mut req_head.uri) {
                        tracing::warn!(
                            listener = %meta.listener_id,
                            error = %e,
                            path = %req_head.uri.path(),
                            "Rejecting HTTP/2 request with unsafe URI path"
                        );
                        let _ = responder.send_early_error(
                            StatusCode::BAD_REQUEST,
                            meta.alt_svc_header.as_ref(),
                            !receiver.is_end_stream(),
                        );
                        let duration_ns =
                            velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                        global_metrics().record_early_completion(
                            PipeKind::BufferedH2H1,
                            StreamCompletion::new(
                                velda_core::Reason::BadRequest,
                                0,
                                responder.last_bytes_tx,
                                duration_ns,
                                0,
                            ),
                        );
                        if emit_telemetry {
                            let host = velda_http2::server::request::extract_host(
                                &req_head.headers,
                                &req_head.uri,
                            );
                            let pq = req_head
                                .uri
                                .path_and_query()
                                .map(|x| x.as_str())
                                .unwrap_or(req_head.uri.path());
                            let (log_url_len, log_url_bytes) =
                                velda_observability::TelemetryRecord::encode_url(
                                    meta.is_tls,
                                    host,
                                    pq,
                                );
                            let log_method = req_head.method;
                            velda_observability::global_telemetry_store().emit(
                                &velda_observability::TelemetryRecord {
                                    request_id: velda_core::request_id::entropy(request_id),
                                    ingress_time_nanos: ingress_nanos,
                                    duration_ns,
                                    peer_ip: meta.peer_ip,
                                    bytes_rx: 0,
                                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                                    upstream_ip: 0,
                                    upstream_port: 0,
                                    status_code: responder.last_status,
                                    route_id: velda_core::UNMATCHED_ROUTE_ID,
                                    upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                    ua_major_version: 0,
                                    rpc_msgs_or_flags: 0,
                                    pipe: velda_core::PipeKind::BufferedH2H1,
                                    reason: velda_core::Reason::BadRequest,
                                    method: log_method,
                                    record_kind: 0,
                                    ua_family: velda_core::UaFamily::None,
                                    ua_os: velda_core::UaOs::Unknown,
                                    url_len: log_url_len,
                                    url_bytes: log_url_bytes,
                                },
                            );
                        }
                        continue;
                    }

                    let host = velda_http2::server::request::extract_host(
                        &req_head.headers,
                        &req_head.uri,
                    );
                    let (log_url_len, log_url_bytes) = if emit_telemetry {
                        let pq = req_head
                            .uri
                            .path_and_query()
                            .map(|x| x.as_str())
                            .unwrap_or(req_head.uri.path());
                        velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
                    } else {
                        (0, [0u8; 184])
                    };

                    let mut http_req = Http2RouteRequest::new(req_head.uri.path());
                    if let Some(h) = host {
                        http_req = http_req.with_host(h);
                    }
                    http_req = http_req.with_method(req_head.method.as_str());

                    let rt = runtime.load();
                    let matched_route = rt
                        .router
                        .route_http2(velda_core::fnv1a_hash_32(&meta.listener_id), &http_req);

                    let Some(route) = matched_route else {
                        consecutive_not_founds += 1;
                        if consecutive_not_founds > MAX_CONSECUTIVE_NOT_FOUNDS {
                            tracing::warn!(
                                listener = %meta.listener_id,
                                peer_ip = %meta.peer_ip,
                                peer_port = u16::from_be(meta.peer_port_be),
                                consecutive = consecutive_not_founds,
                                "Aborting HTTP/2 connection: excessive consecutive non-matching routes (possible scan/flood)"
                            );
                            break;
                        }

                        let _ = responder.send_early_error(
                            StatusCode::NOT_FOUND,
                            meta.alt_svc_header.as_ref(),
                            !receiver.is_end_stream(),
                        );
                        let duration_ns =
                            velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                        global_metrics().record_early_completion(
                            PipeKind::BufferedH2H1,
                            StreamCompletion::new(
                                velda_core::Reason::RouteNotFound,
                                0,
                                responder.last_bytes_tx,
                                duration_ns,
                                0,
                            ),
                        );
                        if emit_telemetry {
                            let log_method = req_head.method;
                            velda_observability::global_telemetry_store().emit(
                                &velda_observability::TelemetryRecord {
                                    request_id: velda_core::request_id::entropy(request_id),
                                    ingress_time_nanos: ingress_nanos,
                                    duration_ns,
                                    peer_ip: meta.peer_ip,
                                    bytes_rx: 0,
                                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                                    upstream_ip: 0,
                                    upstream_port: 0,
                                    status_code: responder.last_status,
                                    route_id: velda_core::UNMATCHED_ROUTE_ID,
                                    upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                    ua_major_version: 0,
                                    rpc_msgs_or_flags: 0,
                                    pipe: velda_core::PipeKind::BufferedH2H1,
                                    reason: velda_core::Reason::RouteNotFound,
                                    method: log_method,
                                    record_kind: 0,
                                    ua_family: velda_core::UaFamily::None,
                                    ua_os: velda_core::UaOs::Unknown,
                                    url_len: log_url_len,
                                    url_bytes: log_url_bytes,
                                },
                            );
                        }
                        continue;
                    };

                    consecutive_not_founds = 0;

                    let route_idx = route.id as usize;
                    let target_upstream_id =
                        rt.route_to_upstream.get(route_idx).copied().unwrap_or(0);

                    let default_upstream = if velda_core::is_container_target(target_upstream_id) {
                        if rt.containers.get(target_upstream_id).is_none() {
                            tracing::error!(
                                listener = %meta.listener_id,
                                route = %route.id,
                                container = %target_upstream_id,
                                "No container configured for route target"
                            );
                            let _ = responder.send_early_error(
                                StatusCode::SERVICE_UNAVAILABLE,
                                meta.alt_svc_header.as_ref(),
                                !receiver.is_end_stream(),
                            );
                            let duration_ns =
                                velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                            global_metrics().record_early_completion(
                                PipeKind::BufferedH2H1,
                                StreamCompletion::new(
                                    velda_core::Reason::ServiceUnavailable,
                                    0,
                                    responder.last_bytes_tx,
                                    duration_ns,
                                    0,
                                ),
                            );
                            continue;
                        }
                        None
                    } else {
                        let Some(upstream_target) =
                            rt.upstreams.http.get(target_upstream_id).cloned()
                        else {
                            tracing::error!(
                                listener = %meta.listener_id,
                                route = %route.id,
                                upstream = %target_upstream_id,
                                "No healthy backend endpoints available for HTTP upstream"
                            );
                            let _ = responder.send_early_error(
                                StatusCode::SERVICE_UNAVAILABLE,
                                meta.alt_svc_header.as_ref(),
                                !receiver.is_end_stream(),
                            );
                            let duration_ns =
                                velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                            global_metrics().record_early_completion(
                                PipeKind::BufferedH2H1,
                                StreamCompletion::new(
                                    velda_core::Reason::ServiceUnavailable,
                                    0,
                                    responder.last_bytes_tx,
                                    duration_ns,
                                    0,
                                ),
                            );
                            if emit_telemetry {
                                let log_method = req_head.method;
                                velda_observability::global_telemetry_store().emit(
                                    &velda_observability::TelemetryRecord {
                                        request_id: velda_core::request_id::entropy(request_id),
                                        ingress_time_nanos: ingress_nanos,
                                        duration_ns,
                                        peer_ip: meta.peer_ip,
                                        bytes_rx: 0,
                                        bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64)
                                            as u32,
                                        upstream_ip: 0,
                                        upstream_port: 0,
                                        status_code: responder.last_status,
                                        route_id: route.id,
                                        upstream_id: target_upstream_id,
                                        ua_major_version: 0,
                                        rpc_msgs_or_flags: 0,
                                        pipe: velda_core::PipeKind::BufferedH2H1,
                                        reason: velda_core::Reason::ServiceUnavailable,
                                        method: log_method,
                                        record_kind: 0,
                                        ua_family: velda_core::UaFamily::None,
                                        ua_os: velda_core::UaOs::Unknown,
                                        url_len: log_url_len,
                                        url_bytes: log_url_bytes,
                                    },
                                );
                            }
                            continue;
                        };
                        Some(upstream_target)
                    };

                    let overload_lvl = rt.overload.level();
                    if overload_lvl.is_shedding() {
                        tracing::warn!(
                            route = %route.id,
                            upstream = %target_upstream_id,
                            overload = ?overload_lvl,
                            "Shedding HTTP/2 request due to memory saturation"
                        );
                        let _ = responder.send_early_error(
                            StatusCode::TOO_MANY_REQUESTS,
                            meta.alt_svc_header.as_ref(),
                            !receiver.is_end_stream(),
                        );
                        let duration_ns =
                            velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                        global_metrics().record_early_completion(
                            PipeKind::BufferedH2H1,
                            StreamCompletion::new(
                                velda_core::Reason::RateLimited,
                                0,
                                responder.last_bytes_tx,
                                duration_ns,
                                0,
                            ),
                        );
                        if emit_telemetry {
                            let log_method = req_head.method;
                            velda_observability::global_telemetry_store().emit(
                                &velda_observability::TelemetryRecord {
                                    request_id: velda_core::request_id::entropy(request_id),
                                    ingress_time_nanos: ingress_nanos,
                                    duration_ns,
                                    peer_ip: meta.peer_ip,
                                    bytes_rx: 0,
                                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                                    upstream_ip: 0,
                                    upstream_port: 0,
                                    status_code: responder.last_status,
                                    route_id: route.id,
                                    upstream_id: target_upstream_id,
                                    ua_major_version: 0,
                                    rpc_msgs_or_flags: 0,
                                    pipe: velda_core::PipeKind::BufferedH2H1,
                                    reason: velda_core::Reason::RateLimited,
                                    method: log_method,
                                    record_kind: 0,
                                    ua_family: velda_core::UaFamily::None,
                                    ua_os: velda_core::UaOs::Unknown,
                                    url_len: log_url_len,
                                    url_bytes: log_url_bytes,
                                },
                            );
                        }
                        if overload_lvl.is_critical() && !is_draining {
                            is_draining = true;
                            conn.graceful_shutdown();
                        }
                        continue;
                    }

                    let ctx = Http2StreamContext {
                        meta: Arc::clone(&meta),
                        config: Arc::clone(&config),
                        default_upstream,
                        default_upstream_id: target_upstream_id,
                        http_upstreams: Arc::clone(&rt.upstreams.http),
                        containers: Arc::clone(&rt.containers),
                        plan: rt.plugins.get_plan(route.id).clone(),
                        request_id,
                        route_id: route.id,
                        ingress_time_nanos: ingress_nanos,
                        emit_telemetry,
                        raw_uri_before_norm,
                    };
                    tokio::spawn(async move {
                        serve_http2_stream(req_head, receiver, responder, ctx).await;
                    });
                }
                Ok(Ok(None)) => break,
                Ok(Err(e)) => {
                    if matches!(e, Http2Outcome::FloodDetected) {
                        tracing::warn!(
                            listener = %meta.listener_id,
                            peer_ip = %meta.peer_ip,
                            peer_port = u16::from_be(meta.peer_port_be),
                            "Aborting HTTP/2 connection: control frame flood detected"
                        );
                    } else {
                        tracing::debug!(
                            listener = %meta.listener_id,
                            peer_ip = %meta.peer_ip,
                            peer_port = u16::from_be(meta.peer_port_be),
                            error = %e,
                            "HTTP/2 stream accept error"
                        );
                    }
                    break;
                }
                Err(_) => {
                    tracing::debug!(
                        listener = %meta.listener_id,
                        timeout_ms = config.idle_timeout_ms,
                        "HTTP/2 stream accept timed out"
                    );
                    break;
                }
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "Failed to complete HTTP/2 server handshake");
        }
    }
}

struct Http2StreamContext {
    meta: Arc<DownstreamMeta>,
    config: Arc<Http2Config>,
    default_upstream: Option<Arc<HttpUpstream>>,
    default_upstream_id: u16,
    http_upstreams: Arc<crate::upstream::SubUpstreamTable<HttpUpstream>>,
    containers: Arc<crate::runtime::ContainerTable>,
    plan: Arc<RoutePluginPlan>,
    request_id: u128,
    route_id: u16,
    ingress_time_nanos: u64,
    emit_telemetry: bool,
    raw_uri_before_norm: Option<http::Uri>,
}

async fn serve_http2_stream(
    mut req_head: Http2ServerRequestHead,
    mut receiver: Http2StreamReceiver,
    responder: Http2Responder,
    ctx: Http2StreamContext,
) {
    let Http2StreamContext {
        meta,
        config,
        default_upstream,
        default_upstream_id,
        http_upstreams,
        containers,
        plan,
        request_id,
        route_id,
        ingress_time_nanos,
        emit_telemetry,
        raw_uri_before_norm,
    } = ctx;
    let mut target_mask: u32 = velda_plugin::target_init(default_upstream_id);
    let mut target_upstream = default_upstream_id;
    let peer_ip = meta.peer_ip;
    let log_method = req_head.method;
    let mut req_state = velda_core::RequestState::new(request_id)
        .with_ingress_time(ingress_time_nanos)
        .with_method(log_method);
    req_state.client_ip = peer_ip;
    req_state.is_tls = meta.is_tls;
    req_state.ja4 = meta.ja4;
    req_state.tls_traits = meta.tls_traits;
    req_state.set_wire_traits(req_head.wire_traits);
    req_state.set_route(route_id);
    req_state.set_upstream(target_upstream);
    let (ua_family, ua_os, ua_major_version) = if emit_telemetry
        && velda_http2::headers::h2_has_bit(
            req_head.headers.proto_mask(),
            velda_http2::headers::H2_BIT_USER_AGENT,
        ) {
        req_head
            .headers
            .get_prehashed(&velda_http2::headers::H2_KEY_USER_AGENT)
            .map(|v| velda_core::lut::classify_user_agent(v.as_bytes()))
            .unwrap_or((velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0))
    } else {
        (velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0)
    };
    let (mut log_url_len, mut log_url_bytes) = if emit_telemetry {
        let host = velda_http2::server::request::extract_host(&req_head.headers, &req_head.uri);
        let pq = req_head
            .uri
            .path_and_query()
            .map(|x| x.as_str())
            .unwrap_or(req_head.uri.path());
        velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
    } else {
        (0, [0u8; 184])
    };

    if !plan.is_empty() {
        let mut short_circuit_resp = None;

        if plan.pre_route_hooks.is_some() || plan.pre_upstream_hooks.is_some() {
            let method = req_head.method;
            let uri = std::mem::take(&mut req_head.uri);
            let headers = std::mem::replace(
                &mut req_head.headers,
                velda_core::memory::header::HeaderWorkspace::detached(),
            );
            let mut l7_req = L7Request::new(
                method,
                uri,
                http::Version::HTTP_2,
                headers,
                velda_core::Body::Empty,
            );
            l7_req.ingress_time_nanos = ingress_time_nanos;
            l7_req.state = req_state;

            if let Some(hooks) = &plan.pre_route_hooks {
                let saved_norm_uri =
                    raw_uri_before_norm.map(|raw_uri| std::mem::replace(&mut l7_req.uri, raw_uri));
                let mut action =
                    velda_plugin::run_pre_route_plan(&plan.arena, hooks, &mut l7_req).await;
                while let Action::Delay { duration, and_then } = action {
                    tokio::time::sleep(duration).await;
                    action = *and_then;
                }
                if let Some(norm_uri) = saved_norm_uri {
                    l7_req.uri = norm_uri;
                }

                match action {
                    Action::Continue => {}
                    Action::Respond(resp) => {
                        short_circuit_resp = Some(resp);
                    }
                    Action::Status(reason) => {
                        let mut resp = velda_http2::server::early_response::status_response(
                            reason,
                            l7_req.headers,
                        );
                        meta.inject_response_headers(&mut resp.headers);
                        let mut responder = responder;
                        if !receiver.is_end_stream() {
                            let _ = responder.send_response_and_cancel_upload(&resp);
                        } else {
                            let _ = responder.send_response(&resp);
                        }
                        let duration_ns =
                            velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
                        global_metrics().record_early_completion(
                            PipeKind::BufferedH2H1,
                            StreamCompletion::new(
                                reason,
                                0,
                                responder.last_bytes_tx,
                                duration_ns,
                                0,
                            ),
                        );
                        if emit_telemetry {
                            velda_observability::global_telemetry_store().emit(
                                &velda_observability::TelemetryRecord {
                                    request_id: velda_core::request_id::entropy(request_id),
                                    ingress_time_nanos,
                                    duration_ns,
                                    peer_ip: l7_req.state.client_ip,
                                    bytes_rx: 0,
                                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                                    upstream_ip: 0,
                                    upstream_port: 0,
                                    status_code: responder.last_status,
                                    route_id,
                                    upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                    ua_major_version,
                                    rpc_msgs_or_flags: 0,
                                    pipe: velda_core::PipeKind::BufferedH2H1,
                                    reason,
                                    method: log_method,
                                    record_kind: 0,
                                    ua_family,
                                    ua_os,
                                    url_len: log_url_len,
                                    url_bytes: log_url_bytes,
                                },
                            );
                        }
                        return;
                    }
                    Action::Delay { .. } => unreachable!(),
                }
            }

            if short_circuit_resp.is_none()
                && !plan.is_request_payload_passthrough()
                && !receiver.is_end_stream()
            {
                match receiver
                    .consume_all_into_slab(Some((&meta.memory_arena, meta.io_owner)))
                    .await
                {
                    Ok(body) => {
                        l7_req.body = body;
                    }
                    Err(err) => {
                        let reason = match err {
                            velda_http2::outcome::Http2Outcome::PayloadTooLarge(_) => {
                                velda_core::Reason::PayloadTooLarge
                            }
                            _ => velda_core::Reason::BadRequest,
                        };
                        let mut resp = velda_http2::server::early_response::status_response(
                            reason,
                            l7_req.headers,
                        );
                        meta.inject_response_headers(&mut resp.headers);
                        let mut responder = responder;
                        let _ = responder.send_response_and_cancel_upload(&resp);
                        return;
                    }
                }
            }

            if short_circuit_resp.is_none()
                && let Some(hooks) = &plan.pre_upstream_hooks
            {
                let mut action = velda_plugin::run_pre_upstream_plan(
                    &plan.arena,
                    hooks,
                    &mut l7_req,
                    &mut target_mask,
                )
                .await;
                target_upstream = velda_plugin::target_primary(target_mask)
                    .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID);
                l7_req.state.set_upstream(target_upstream);
                while let Action::Delay { duration, and_then } = action {
                    tokio::time::sleep(duration).await;
                    action = *and_then;
                }

                match action {
                    Action::Continue => {}
                    Action::Respond(resp) => {
                        short_circuit_resp = Some(resp);
                    }
                    Action::Status(reason) => {
                        let mut resp = velda_http2::server::early_response::status_response(
                            reason,
                            l7_req.headers,
                        );
                        meta.inject_response_headers(&mut resp.headers);
                        let mut responder = responder;
                        if !receiver.is_end_stream() {
                            let _ = responder.send_response_and_cancel_upload(&resp);
                        } else {
                            let _ = responder.send_response(&resp);
                        }
                        let duration_ns =
                            velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
                        global_metrics().record_early_completion(
                            PipeKind::BufferedH2H1,
                            StreamCompletion::new(
                                reason,
                                0,
                                responder.last_bytes_tx,
                                duration_ns,
                                0,
                            ),
                        );
                        if emit_telemetry {
                            velda_observability::global_telemetry_store().emit(
                                &velda_observability::TelemetryRecord {
                                    request_id: velda_core::request_id::entropy(request_id),
                                    ingress_time_nanos,
                                    duration_ns,
                                    peer_ip: l7_req.state.client_ip,
                                    bytes_rx: 0,
                                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                                    upstream_ip: 0,
                                    upstream_port: 0,
                                    status_code: responder.last_status,
                                    route_id,
                                    upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                    ua_major_version,
                                    rpc_msgs_or_flags: 0,
                                    pipe: velda_core::PipeKind::BufferedH2H1,
                                    reason,
                                    method: log_method,
                                    record_kind: 0,
                                    ua_family,
                                    ua_os,
                                    url_len: log_url_len,
                                    url_bytes: log_url_bytes,
                                },
                            );
                        }
                        return;
                    }
                    Action::Delay { .. } => unreachable!(),
                }
            }

            if let Some(mut resp) = short_circuit_resp {
                resp.headers
                    .set_request_id(l7_req.headers.request_id().clone());
                if resp.headers.get(http::header::CACHE_CONTROL).is_none() {
                    resp.headers.insert(
                        http::header::CACHE_CONTROL,
                        HeaderValue::from_static("no-store"),
                    );
                }
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &l7_req.state,
                        &l7_req.headers,
                        &mut resp,
                    )
                    .await;
                }
                meta.inject_response_headers(&mut resp.headers);
                let reason = crate::pipeline::reason_from_http(resp.status);
                let mut responder = responder;
                if !receiver.is_end_stream() {
                    let _ = responder.send_response_and_cancel_upload(&resp);
                } else {
                    let _ = responder.send_response(&resp);
                }
                let duration_ns =
                    velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
                global_metrics().record_early_completion(
                    PipeKind::BufferedH2H1,
                    StreamCompletion::new(reason, 0, responder.last_bytes_tx, duration_ns, 0),
                );
                if emit_telemetry {
                    velda_observability::global_telemetry_store().emit(
                        &velda_observability::TelemetryRecord {
                            request_id: velda_core::request_id::entropy(request_id),
                            ingress_time_nanos,
                            duration_ns,
                            peer_ip: l7_req.state.client_ip,
                            bytes_rx: 0,
                            bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                            upstream_ip: 0,
                            upstream_port: 0,
                            status_code: responder.last_status,
                            route_id,
                            upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                            ua_major_version,
                            rpc_msgs_or_flags: 0,
                            pipe: velda_core::PipeKind::BufferedH2H1,
                            reason,
                            method: log_method,
                            record_kind: 0,
                            ua_family,
                            ua_os,
                            url_len: log_url_len,
                            url_bytes: log_url_bytes,
                        },
                    );
                }
                return;
            }

            if !l7_req.body.is_empty() {
                receiver.set_prebuffered_body(l7_req.body);
            }
            req_state = l7_req.state;
            req_head.headers = l7_req.headers;
            req_head.uri = l7_req.uri;
            req_head.method = l7_req.method;
            if emit_telemetry {
                let (re_len, re_bytes) = {
                    let host = velda_http2::server::request::extract_host(
                        &req_head.headers,
                        &req_head.uri,
                    );
                    let pq = req_head
                        .uri
                        .path_and_query()
                        .map(|x| x.as_str())
                        .unwrap_or(req_head.uri.path());
                    velda_observability::TelemetryRecord::encode_url(meta.is_tls, host, pq)
                };
                log_url_len = re_len;
                log_url_bytes = re_bytes;
            }
        }
    }

    if velda_core::is_container_target(target_upstream) {
        let mut responder = responder;
        let Some(worker) = containers.get(target_upstream) else {
            let _ = responder.send_early_error(
                StatusCode::SERVICE_UNAVAILABLE,
                meta.alt_svc_header.as_ref(),
                !receiver.is_end_stream(),
            );
            return;
        };
        let mut l7_req = L7Request::new(
            req_head.method,
            req_head.uri,
            http::Version::HTTP_2,
            req_head.headers,
            velda_core::Body::Empty,
        );
        l7_req.ingress_time_nanos = ingress_time_nanos;
        l7_req.state = req_state;

        let max_body = worker.max_request_body_bytes() as usize;
        if !receiver.is_end_stream() && max_body > 0 {
            match receiver
                .consume_all_into_slab(Some((&meta.memory_arena, meta.io_owner)))
                .await
            {
                Ok(body) => {
                    if body.len() > max_body {
                        let mut resp = velda_http2::server::early_response::status_response(
                            velda_core::Reason::PayloadTooLarge,
                            l7_req.headers,
                        );
                        meta.inject_response_headers(&mut resp.headers);
                        let _ = responder.send_response_and_cancel_upload(&resp);
                        return;
                    }
                    l7_req.body = body;
                }
                Err(err) => {
                    let reason = match err {
                        velda_http2::outcome::Http2Outcome::PayloadTooLarge(_) => {
                            velda_core::Reason::PayloadTooLarge
                        }
                        _ => velda_core::Reason::BadRequest,
                    };
                    let mut resp = velda_http2::server::early_response::status_response(
                        reason,
                        l7_req.headers,
                    );
                    meta.inject_response_headers(&mut resp.headers);
                    let _ = responder.send_response_and_cancel_upload(&resp);
                    return;
                }
            }
        }

        let bytes_rx = l7_req.body.len() as u64;
        let mut resp = worker.handle_http(&mut l7_req).await;
        resp.headers
            .set_request_id(l7_req.headers.request_id().clone());
        if let Some(post_hooks) = &plan.post_response_hooks {
            velda_plugin::run_post_response_plan(
                &plan.arena,
                post_hooks,
                &l7_req.state,
                &l7_req.headers,
                &mut resp,
            )
            .await;
        }
        meta.inject_response_headers(&mut resp.headers);
        let reason = crate::pipeline::reason_from_http(resp.status);
        if !receiver.is_end_stream() {
            let _ = responder.send_response_and_cancel_upload(&resp);
        } else {
            let _ = responder.send_response(&resp);
        }
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH2H1,
            StreamCompletion::new(reason, bytes_rx, responder.last_bytes_tx, duration_ns, 0),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos,
                    duration_ns,
                    peer_ip: l7_req.state.client_ip,
                    bytes_rx: bytes_rx.min(u32::MAX as u64) as u32,
                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code: responder.last_status,
                    route_id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH2H1,
                    reason,
                    method: log_method,
                    record_kind: 0,
                    ua_family,
                    ua_os,
                    url_len: log_url_len,
                    url_bytes: log_url_bytes,
                },
            );
        }
        return;
    }

    let upstream_target = if let (true, Some(target)) =
        (target_upstream == default_upstream_id, default_upstream)
    {
        target
    } else if let Some(target) = http_upstreams.get(target_upstream) {
        target.clone()
    } else {
        tracing::error!(
            listener = %meta.listener_id,
            upstream = %target_upstream,
            "No HTTP upstream configured"
        );
        let mut responder = responder;
        let _ = responder.send_early_error(
            StatusCode::SERVICE_UNAVAILABLE,
            meta.alt_svc_header.as_ref(),
            !receiver.is_end_stream(),
        );
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH2H1,
            StreamCompletion::new(
                velda_core::Reason::ServiceUnavailable,
                0,
                responder.last_bytes_tx,
                duration_ns,
                0,
            ),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(request_id),
                    ingress_time_nanos,
                    duration_ns,
                    peer_ip: meta.peer_ip,
                    bytes_rx: 0,
                    bytes_tx: responder.last_bytes_tx.min(u32::MAX as u64) as u32,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code: responder.last_status,
                    route_id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH2H1,
                    reason: velda_core::Reason::ServiceUnavailable,
                    method: log_method,
                    record_kind: 0,
                    ua_family,
                    ua_os,
                    url_len: log_url_len,
                    url_bytes: log_url_bytes,
                },
            );
        }
        return;
    };

    let has_upload_body = !receiver.is_end_stream();
    let is_sse = velda_http2::headers::h2_has_bit(
        req_head.headers.proto_mask(),
        velda_http2::headers::H2_BIT_ACCEPT,
    ) && req_head
        .headers
        .get_prehashed(&velda_http2::headers::H2_KEY_ACCEPT)
        .is_some_and(|a| {
            a.as_bytes()
                .windows(b"text/event-stream".len())
                .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
        });
    if let Some(mirror_up) = velda_plugin::target_mirror(target_mask)
        .filter(|&m| m != target_upstream)
        .and_then(|m| http_upstreams.get(m))
    {
        crate::pipeline::mirror::attach_h2_mirror(&mut receiver, &req_head, mirror_up);
    }

    let (outcome, pipe_kind) = match upstream_target.as_ref() {
        HttpUpstream::Http2(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http2PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH2H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::buffered::serve_h2(
                        req_head, receiver, responder, meta, *config, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http2PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH2H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h2(
                        req_head, receiver, responder, meta, *config, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http2PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH2H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::client_stream::serve_h2(
                        req_head, receiver, responder, meta, *config, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http2PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH2H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h2(
                        req_head, receiver, responder, meta, *config, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
        },
        HttpUpstream::Http1(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http1PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH2H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::buffered::serve_h1(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http1PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH2H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h1(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http1PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH2H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::client_stream::serve_h1(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http1PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH2H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h1(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
        },
        HttpUpstream::Http3(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http3PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH2H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::buffered::serve_h3(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http3PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH2H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h3(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http3PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH2H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::client_stream::serve_h3(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
            Http3PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH2H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h3(
                        req_head, receiver, responder, meta, upstream, &req_state, &plan,
                    )
                    .await,
                    PIPE,
                )
            }
        },
    };

    let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_time_nanos);
    global_metrics().record_stream_completion(
        pipe_kind,
        StreamCompletion::new(
            outcome.reason,
            outcome.bytes_rx,
            outcome.bytes_tx,
            duration_ns,
            0,
        ),
    );
    if emit_telemetry {
        let (upstream_ip, upstream_port) = outcome
            .upstream_addr
            .map(|a| {
                (
                    if velda_core::lut::ip::is_v4_u128(a.0) {
                        (a.0 & 0xFFFF_FFFF) as u32
                    } else {
                        0
                    },
                    u16::from_be(a.1),
                )
            })
            .unwrap_or((0, 0));
        velda_observability::global_telemetry_store().emit(&velda_observability::TelemetryRecord {
            request_id: velda_core::request_id::entropy(request_id),
            ingress_time_nanos,
            duration_ns,
            peer_ip,
            bytes_rx: outcome.bytes_rx.min(u32::MAX as u64) as u32,
            bytes_tx: outcome.bytes_tx.min(u32::MAX as u64) as u32,
            upstream_ip,
            upstream_port,
            status_code: outcome.status_code,
            route_id,
            upstream_id: target_upstream,
            ua_major_version,
            rpc_msgs_or_flags: 0,
            pipe: pipe_kind,
            reason: outcome.reason,
            method: log_method,
            record_kind: 0,
            ua_family,
            ua_os,
            url_len: log_url_len,
            url_bytes: log_url_bytes,
        });
    }
}
