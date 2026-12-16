use std::sync::Arc;

use http::StatusCode;
use http::header::HeaderValue;
use velda_core::{Action, L7Request, PipeKind};
use velda_http1::strategy::Http1PipeStrategy;
use velda_http2::strategy::Http2PipeStrategy;
use velda_http3::server::connection::OutgoingDatagram;
use velda_http3::strategy::Http3PipeStrategy;
use velda_ingress::IngressUdpSocket;
use velda_observability::sampling::TelemetrySampling;
use velda_observability::{StreamCompletion, global_metrics};
use velda_router::Http3RouteRequest;
use velda_sock::Datagram;

use super::engine::{Http3WorkerPool, get_or_init_h3_workers};
use super::pipe;
use crate::pipeline::PipeOutcome;
use crate::runtime::SharedRuntime;
use crate::upstream::HttpUpstream;

#[repr(align(64))]
pub(super) struct CacheAlignedAtomicU64(pub(super) std::sync::atomic::AtomicU64);

static H3_TOTAL_DECODED: CacheAlignedAtomicU64 =
    CacheAlignedAtomicU64(std::sync::atomic::AtomicU64::new(0));
pub(super) static H3_TOTAL_RESP_SENT: CacheAlignedAtomicU64 =
    CacheAlignedAtomicU64(std::sync::atomic::AtomicU64::new(0));

pub(crate) async fn send_outgoing_packets(
    socket: &IngressUdpSocket,
    packets: Vec<OutgoingDatagram>,
) {
    if packets.is_empty() {
        return;
    }

    let mut non_gso_batch: [(&[u8], u128, u16); 64] = [(&[], 0, 0); 64];
    let mut batch_count = 0;

    for pkt in &packets {
        let (peer_ip, peer_port_be) = (pkt.peer_ip, pkt.peer_port_be);
        if let Some(seg) = pkt.segment_size
            && seg > 0
            && pkt.payload.len() > seg as usize
        {
            if batch_count > 0 {
                flush_non_gso_batch(socket, &non_gso_batch[..batch_count]).await;
                batch_count = 0;
            }

            if let Some(res) =
                socket.try_send_gso_aware(&pkt.payload, Some(seg), peer_ip, peer_port_be)
            {
                if let Err(e) = res {
                    tracing::warn!(
                        peer = %velda_sock::format_raw_addr(peer_ip, peer_port_be),
                        segment_size = seg,
                        error = %e,
                        "Failed to send outgoing QUIC packet via try_send_gso_aware"
                    );
                }
            } else if let Err(e) = socket
                .send_gso_aware(&pkt.payload, Some(seg), peer_ip, peer_port_be)
                .await
            {
                tracing::warn!(
                    peer = %velda_sock::format_raw_addr(peer_ip, peer_port_be),
                    segment_size = seg,
                    error = %e,
                    "Failed to send outgoing QUIC packet via send_gso_aware"
                );
            }
        } else {
            non_gso_batch[batch_count] = (&pkt.payload, peer_ip, peer_port_be);
            batch_count += 1;
            if batch_count == 64 {
                flush_non_gso_batch(socket, &non_gso_batch[..batch_count]).await;
                batch_count = 0;
            }
        }
    }

    if batch_count > 0 {
        flush_non_gso_batch(socket, &non_gso_batch[..batch_count]).await;
    }
}

async fn flush_non_gso_batch(socket: &IngressUdpSocket, batch: &[(&[u8], u128, u16)]) {
    let mut sent = socket.try_send_batch(batch);
    while sent < batch.len() {
        let (buf, target_ip, target_port_be) = batch[sent];
        if let Err(e) = socket.send_to(buf, target_ip, target_port_be).await {
            tracing::warn!(
                peer = %velda_sock::format_raw_addr(target_ip, target_port_be),
                error = %e,
                "Failed to send packet via fallback send_to in flush_non_gso_batch"
            );
        }
        sent += 1;
    }
}

pub(crate) async fn handle_http3_udp(
    listener_id: Arc<str>,
    socket: Arc<IngressUdpSocket>,
    datagram: Datagram,
    _config: velda_http3::config::Http3Config,
    sampling: TelemetrySampling,
    runtime: &SharedRuntime,
    precomputed_workers: Option<&Http3WorkerPool>,
) {
    let peer = velda_sock::raw_to_socket_addr(datagram.peer_ip, datagram.peer_port_be);

    let worker = if let Some(pool) = precomputed_workers {
        pool.get_worker_for_socket(&socket)
    } else {
        let Some(pool) = get_or_init_h3_workers(&listener_id, runtime) else {
            tracing::warn!(
                listener = %listener_id,
                peer = %peer,
                "Received UDP datagram, but no HTTP/3 engine is compiled"
            );
            return;
        };
        pool.get_worker_for_socket(&socket)
    };

    worker.register_socket(&socket);

    let now = std::time::Instant::now();
    let (outgoing, requests) = {
        let mut engine = worker.engine.lock();
        engine.handle_datagram(
            now,
            datagram.peer_ip,
            datagram.peer_port_be,
            Some((datagram.local_ip, datagram.local_port_be)),
            datagram.data(),
        )
    };
    worker.notify.notify_one();

    send_outgoing_packets(&socket, outgoing).await;

    let n_reqs = requests.len() as u64;
    if n_reqs > 0 {
        let dec = H3_TOTAL_DECODED
            .0
            .fetch_add(n_reqs, std::sync::atomic::Ordering::Relaxed)
            + n_reqs;
        let sent = H3_TOTAL_RESP_SENT
            .0
            .load(std::sync::atomic::Ordering::Relaxed);
        tracing::trace!(
            decoded = dec,
            sent = sent,
            in_flight = dec - sent,
            "H3 INGRESS STATS"
        );
    }

    let peer_ip = velda_core::lut::ip::encode_ip_u128(peer.ip());

    for req_event in requests {
        let worker = worker.clone();
        let lid = listener_id.clone();
        let runtime = runtime.clone();
        let emit_telemetry = sampling.should_sample();

        tokio::spawn(async move {
            let mut req = req_event.request;
            req.state.client_ip = peer_ip;
            let req_id_header = req.headers.request_id().clone();
            let (log_url_len, log_url_bytes) = if emit_telemetry {
                let host = velda_http3::server::header::extract_host(&req.headers, &req.uri);
                let pq = req
                    .uri
                    .path_and_query()
                    .map(|x| x.as_str())
                    .unwrap_or(req.uri.path());
                velda_observability::TelemetryRecord::encode_url(true, host, pq)
            } else {
                (0, [0u8; 184])
            };

            let responder = super::engine::Http3Responder::new(
                req_event.handle,
                req_event.stream_id,
                worker.response_tx.clone(),
            )
            .with_request_id(Some(req_id_header.clone()));

            tracing::debug!(
                method = %req.method,
                path = %req.uri.path(),
                peer = %peer,
                early_data = req_event.is_early_data,
                "Decoded HTTP/3 request from UDP"
            );

            if req_event.is_early_data && !req.method.is_safe() {
                tracing::debug!(
                    listener = %lid,
                    method = %req.method,
                    path = %req.uri.path(),
                    "Rejecting non-idempotent HTTP/3 request received in 0-RTT early data (RFC 8470)"
                );
                let _ = responder
                    .send_response(
                        velda_http3::server::early_response::precompiled_early_response(
                            StatusCode::TOO_EARLY,
                            Some(&req_id_header),
                        ),
                    )
                    .await;
                let duration_ns =
                    velda_core::clock::now_unix_nanos().saturating_sub(req.ingress_time_nanos);
                global_metrics().record_early_completion(
                    PipeKind::BufferedH3H1,
                    StreamCompletion::new(
                        velda_core::Reason::BadRequest,
                        req.body.len() as u64,
                        0,
                        duration_ns,
                        0,
                    ),
                );
                if emit_telemetry {
                    let log_method = req.method;
                    velda_observability::global_telemetry_store().emit(
                        &velda_observability::TelemetryRecord {
                            request_id: velda_core::request_id::entropy(req.state.request_id),
                            ingress_time_nanos: req.ingress_time_nanos,
                            duration_ns,
                            peer_ip: req.state.client_ip,
                            bytes_rx: req.body.len() as u32,
                            bytes_tx: 0,
                            upstream_ip: 0,
                            upstream_port: 0,
                            status_code: StatusCode::TOO_EARLY.as_u16(),
                            route_id: velda_core::UNMATCHED_ROUTE_ID,
                            upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                            ua_major_version: 0,
                            rpc_msgs_or_flags: 0,
                            pipe: velda_core::PipeKind::BufferedH3H1,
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
                return;
            }
            let raw_uri_before_norm = {
                let p = req.uri.path();
                let b = p.as_bytes();
                if b.iter().any(|&c| c == b'%' || c == b'\\' || c == b';')
                    || b.windows(2).any(|w| w == b".." || w == b"//")
                    || p.ends_with("/.")
                {
                    Some(req.uri.clone())
                } else {
                    None
                }
            };
            if let Err(e) = velda_http3::server::path::normalize_path(&mut req.uri) {
                tracing::debug!(
                    listener = %lid,
                    error = %e,
                    path = %req.uri.path(),
                    "Rejecting HTTP/3 request with unsafe URI path"
                );
                let _ = responder
                    .send_response(
                        velda_http3::server::early_response::precompiled_early_response(
                            StatusCode::BAD_REQUEST,
                            Some(&req_id_header),
                        ),
                    )
                    .await;
                let duration_ns =
                    velda_core::clock::now_unix_nanos().saturating_sub(req.ingress_time_nanos);
                global_metrics().record_early_completion(
                    PipeKind::BufferedH3H1,
                    StreamCompletion::new(
                        velda_core::Reason::BadRequest,
                        req.body.len() as u64,
                        0,
                        duration_ns,
                        0,
                    ),
                );
                if emit_telemetry {
                    let log_method = req.method;
                    velda_observability::global_telemetry_store().emit(
                        &velda_observability::TelemetryRecord {
                            request_id: velda_core::request_id::entropy(req.state.request_id),
                            ingress_time_nanos: req.ingress_time_nanos,
                            duration_ns,
                            peer_ip: req.state.client_ip,
                            bytes_rx: req.body.len() as u32,
                            bytes_tx: 0,
                            upstream_ip: 0,
                            upstream_port: 0,
                            status_code: StatusCode::BAD_REQUEST.as_u16(),
                            route_id: velda_core::UNMATCHED_ROUTE_ID,
                            upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                            ua_major_version: 0,
                            rpc_msgs_or_flags: 0,
                            pipe: velda_core::PipeKind::BufferedH3H1,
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
                return;
            }

            process_http3_request(
                req,
                raw_uri_before_norm,
                &lid,
                emit_telemetry,
                &runtime,
                responder,
            )
            .await;
        });
    }
}

async fn process_http3_request(
    mut req: L7Request,
    raw_uri_before_norm: Option<http::Uri>,
    listener_id: &str,
    emit_telemetry: bool,
    runtime: &SharedRuntime,
    responder: super::engine::Http3Responder,
) {
    let ingress_nanos = req.ingress_time_nanos;
    let host = velda_http3::server::header::extract_host(&req.headers, &req.uri);
    let mut http_req = Http3RouteRequest::new(req.uri.path());
    if let Some(h) = host {
        http_req = http_req.with_host(h);
    }
    http_req = http_req.with_method(req.method.as_str());

    let (ua_family, ua_os, ua_major_version) = if emit_telemetry
        && velda_http3::headers::h3_has_bit(
            req.headers.proto_mask(),
            velda_http3::headers::H3_BIT_USER_AGENT,
        ) {
        req.headers
            .get_prehashed(&velda_http3::headers::H3_KEY_USER_AGENT)
            .map(|v| velda_core::lut::classify_user_agent(v.as_bytes()))
            .unwrap_or((velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0))
    } else {
        (velda_core::UaFamily::None, velda_core::UaOs::Unknown, 0)
    };
    let log_method = req.method;
    let (mut log_url_len, mut log_url_bytes) = if emit_telemetry {
        let pq = req
            .uri
            .path_and_query()
            .map(|x| x.as_str())
            .unwrap_or(req.uri.path());
        velda_observability::TelemetryRecord::encode_url(true, host, pq)
    } else {
        (0, [0u8; 184])
    };

    let rt = runtime.load();
    let Some(route) = rt
        .router
        .route_http3(velda_core::fnv1a_hash_32(listener_id), &http_req)
    else {
        tracing::debug!(
            listener = %listener_id,
            path = %req.uri.path(),
            host = ?host,
            method = %req.method,
            "No HTTP/3 route matched"
        );
        let _ = responder
            .send_response(
                velda_http3::server::early_response::precompiled_early_response(
                    StatusCode::NOT_FOUND,
                    Some(req.headers.request_id()),
                ),
            )
            .await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH3H1,
            StreamCompletion::new(
                velda_core::Reason::RouteNotFound,
                req.body.len() as u64,
                0,
                duration_ns,
                0,
            ),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(req.state.request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: req.state.client_ip,
                    bytes_rx: req.body.len() as u32,
                    bytes_tx: 0,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code: StatusCode::NOT_FOUND.as_u16(),
                    route_id: velda_core::UNMATCHED_ROUTE_ID,
                    upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH3H1,
                    reason: velda_core::Reason::RouteNotFound,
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

    let route_idx = route.id as usize;
    let default_upstream: u16 = rt.route_to_upstream.get(route_idx).copied().unwrap_or(0);
    let mut target_mask: u32 = velda_plugin::target_init(default_upstream);
    let mut target_upstream: u16 = default_upstream;
    req.state.set_route(route.id);
    req.state.set_upstream(target_upstream);

    let plan = rt.plugins.get_plan(route.id);
    if !plan.is_empty() {
        let mut short_circuit_resp = None;

        if let Some(hooks) = &plan.pre_route_hooks {
            let saved_norm_uri =
                raw_uri_before_norm.map(|raw_uri| std::mem::replace(&mut req.uri, raw_uri));
            let mut action = velda_plugin::run_pre_route_plan(&plan.arena, hooks, &mut req).await;
            while let Action::Delay { duration, and_then } = action {
                tokio::time::sleep(duration).await;
                action = *and_then;
            }
            if let Some(norm_uri) = saved_norm_uri {
                req.uri = norm_uri;
            }

            match action {
                Action::Continue => {}
                Action::Respond(resp) => {
                    short_circuit_resp = Some(resp);
                }
                Action::Status(reason) => {
                    let resp = velda_http3::status_response(reason, req.headers);
                    let status_code = resp.status.as_u16();
                    let bytes_tx = resp.body.len() as u64;
                    let _ = responder.send_response(resp).await;
                    let duration_ns =
                        velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                    global_metrics().record_early_completion(
                        PipeKind::BufferedH3H1,
                        StreamCompletion::new(
                            reason,
                            req.body.len() as u64,
                            bytes_tx,
                            duration_ns,
                            0,
                        ),
                    );
                    if emit_telemetry {
                        velda_observability::global_telemetry_store().emit(
                            &velda_observability::TelemetryRecord {
                                request_id: velda_core::request_id::entropy(req.state.request_id),
                                ingress_time_nanos: ingress_nanos,
                                duration_ns,
                                peer_ip: req.state.client_ip,
                                bytes_rx: req.body.len() as u32,
                                bytes_tx: bytes_tx.min(u32::MAX as u64) as u32,
                                upstream_ip: 0,
                                upstream_port: 0,
                                status_code,
                                route_id: route.id,
                                upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                ua_major_version,
                                rpc_msgs_or_flags: 0,
                                pipe: velda_core::PipeKind::BufferedH3H1,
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
            && let Some(hooks) = &plan.pre_upstream_hooks
        {
            let mut action =
                velda_plugin::run_pre_upstream_plan(&plan.arena, hooks, &mut req, &mut target_mask)
                    .await;
            target_upstream = velda_plugin::target_primary(target_mask)
                .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID);
            req.state.set_upstream(target_upstream);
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
                    let resp = velda_http3::status_response(reason, req.headers);
                    let status_code = resp.status.as_u16();
                    let bytes_tx = resp.body.len() as u64;
                    let _ = responder.send_response(resp).await;
                    let duration_ns =
                        velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
                    global_metrics().record_early_completion(
                        PipeKind::BufferedH3H1,
                        StreamCompletion::new(
                            reason,
                            req.body.len() as u64,
                            bytes_tx,
                            duration_ns,
                            0,
                        ),
                    );
                    if emit_telemetry {
                        velda_observability::global_telemetry_store().emit(
                            &velda_observability::TelemetryRecord {
                                request_id: velda_core::request_id::entropy(req.state.request_id),
                                ingress_time_nanos: ingress_nanos,
                                duration_ns,
                                peer_ip: req.state.client_ip,
                                bytes_rx: req.body.len() as u32,
                                bytes_tx: bytes_tx.min(u32::MAX as u64) as u32,
                                upstream_ip: 0,
                                upstream_port: 0,
                                status_code,
                                route_id: route.id,
                                upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                                ua_major_version,
                                rpc_msgs_or_flags: 0,
                                pipe: velda_core::PipeKind::BufferedH3H1,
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
                .set_request_id(req.headers.request_id().clone());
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
                    &req.state,
                    &req.uri,
                    &req.headers,
                    &mut resp,
                )
                .await;
            }
            let reason = crate::pipeline::reason_from_http(resp.status);
            let status_code = resp.status.as_u16();
            let bytes_tx = resp.body.len() as u64;
            let _ = responder.send_response(resp).await;
            let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
            global_metrics().record_early_completion(
                PipeKind::BufferedH3H1,
                StreamCompletion::new(reason, req.body.len() as u64, bytes_tx, duration_ns, 0),
            );
            if emit_telemetry {
                velda_observability::global_telemetry_store().emit(
                    &velda_observability::TelemetryRecord {
                        request_id: velda_core::request_id::entropy(req.state.request_id),
                        ingress_time_nanos: ingress_nanos,
                        duration_ns,
                        peer_ip: req.state.client_ip,
                        bytes_rx: req.body.len() as u32,
                        bytes_tx: bytes_tx.min(u32::MAX as u64) as u32,
                        upstream_ip: 0,
                        upstream_port: 0,
                        status_code,
                        route_id: route.id,
                        upstream_id: velda_core::UNASSIGNED_UPSTREAM_ID,
                        ua_major_version,
                        rpc_msgs_or_flags: 0,
                        pipe: velda_core::PipeKind::BufferedH3H1,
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
    }

    if emit_telemetry {
        let (re_len, re_bytes) = {
            let host = velda_http3::server::header::extract_host(&req.headers, &req.uri);
            let pq = req
                .uri
                .path_and_query()
                .map(|x| x.as_str())
                .unwrap_or(req.uri.path());
            velda_observability::TelemetryRecord::encode_url(true, host, pq)
        };
        log_url_len = re_len;
        log_url_bytes = re_bytes;
    }

    if velda_core::is_container_target(target_upstream) {
        let overload_lvl = rt.overload.level();
        if overload_lvl.is_shedding() {
            let _ = responder
                .send_response(
                    velda_http3::server::early_response::precompiled_early_response(
                        StatusCode::TOO_MANY_REQUESTS,
                        Some(req.headers.request_id()),
                    ),
                )
                .await;
            return;
        }
        let Some(worker) = rt.containers.get(target_upstream) else {
            let _ = responder
                .send_response(
                    velda_http3::server::early_response::precompiled_early_response(
                        StatusCode::SERVICE_UNAVAILABLE,
                        Some(req.headers.request_id()),
                    ),
                )
                .await;
            return;
        };
        let bytes_rx = req.body.len() as u64;
        let mut resp = worker.handle_http(&mut req).await;
        resp.headers
            .set_request_id(req.headers.request_id().clone());
        if let Some(post_hooks) = &plan.post_response_hooks {
            velda_plugin::run_post_response_plan(
                &plan.arena,
                post_hooks,
                &req.state,
                &req.uri,
                &req.headers,
                &mut resp,
            )
            .await;
        }
        let reason = crate::pipeline::reason_from_http(resp.status);
        let status_code = resp.status.as_u16();
        let bytes_tx = resp.body.len() as u64;
        let _ = responder.send_response(resp).await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH3H1,
            StreamCompletion::new(reason, bytes_rx, bytes_tx, duration_ns, 0),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(req.state.request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: req.state.client_ip,
                    bytes_rx: bytes_rx.min(u32::MAX as u64) as u32,
                    bytes_tx: bytes_tx.min(u32::MAX as u64) as u32,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code,
                    route_id: route.id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH3H1,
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

    let Some(upstream_target) = rt.upstreams.http.get(target_upstream) else {
        tracing::error!(
            listener = %listener_id,
            route = %route.id,
            upstream = %target_upstream,
            "No HTTP upstream configured"
        );
        let _ = responder
            .send_response(
                velda_http3::server::early_response::precompiled_early_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    Some(req.headers.request_id()),
                ),
            )
            .await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH3H1,
            StreamCompletion::new(
                velda_core::Reason::ServiceUnavailable,
                req.body.len() as u64,
                0,
                duration_ns,
                0,
            ),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(req.state.request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: req.state.client_ip,
                    bytes_rx: req.body.len() as u32,
                    bytes_tx: 0,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
                    route_id: route.id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH3H1,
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

    let overload_lvl = rt.overload.level();
    if overload_lvl.is_shedding() {
        tracing::warn!(
            route = %route.id,
            upstream = %target_upstream,
            overload = ?overload_lvl,
            "Shedding HTTP/3 request due to memory saturation"
        );
        let _ = responder
            .send_response(
                velda_http3::server::early_response::precompiled_early_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    Some(req.headers.request_id()),
                ),
            )
            .await;
        let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
        global_metrics().record_early_completion(
            PipeKind::BufferedH3H1,
            StreamCompletion::new(
                velda_core::Reason::RateLimited,
                req.body.len() as u64,
                0,
                duration_ns,
                0,
            ),
        );
        if emit_telemetry {
            velda_observability::global_telemetry_store().emit(
                &velda_observability::TelemetryRecord {
                    request_id: velda_core::request_id::entropy(req.state.request_id),
                    ingress_time_nanos: ingress_nanos,
                    duration_ns,
                    peer_ip: req.state.client_ip,
                    bytes_rx: req.body.len() as u32,
                    bytes_tx: 0,
                    upstream_ip: 0,
                    upstream_port: 0,
                    status_code: StatusCode::TOO_MANY_REQUESTS.as_u16(),
                    route_id: route.id,
                    upstream_id: target_upstream,
                    ua_major_version,
                    rpc_msgs_or_flags: 0,
                    pipe: velda_core::PipeKind::BufferedH3H1,
                    reason: velda_core::Reason::RateLimited,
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

    let h3_mask = req.headers.proto_mask();
    let has_upload_body = !req.body.is_empty()
        || (velda_http3::headers::h3_has_bit(h3_mask, velda_http3::headers::H3_BIT_CONTENT_LENGTH)
            && req
                .headers
                .get_prehashed(&velda_http3::headers::H3_KEY_CONTENT_LENGTH)
                .is_some_and(|cl| cl.to_str().map(|s| s.trim() != "0").unwrap_or(false)))
        || (velda_http3::headers::h3_has_bit(
            h3_mask,
            velda_http3::headers::H3_BIT_TRANSFER_ENCODING,
        ) && req
            .headers
            .get_prehashed(&velda_http3::headers::H3_KEY_TRANSFER_ENCODING)
            .is_some_and(|te| {
                te.as_bytes()
                    .windows(b"chunked".len())
                    .any(|w| w.eq_ignore_ascii_case(b"chunked"))
            }));
    let is_sse = velda_http3::headers::h3_has_bit(h3_mask, velda_http3::headers::H3_BIT_ACCEPT)
        && req
            .headers
            .get_prehashed(&velda_http3::headers::H3_KEY_ACCEPT)
            .is_some_and(|a| {
                a.as_bytes()
                    .windows(b"text/event-stream".len())
                    .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
            });

    if let Some(mirror_id) = velda_plugin::target_mirror(target_mask)
        && mirror_id != target_upstream
        && let Some(mirror_up) = rt.upstreams.http.get(mirror_id)
    {
        crate::pipeline::mirror::dispatch_http_mirror(
            Arc::clone(mirror_up),
            req.method,
            req.uri.clone(),
            req.headers.clone(),
            req.body.clone(),
        );
    }

    let (outcome, pipe_kind): (PipeOutcome, PipeKind) = match upstream_target.as_ref() {
        HttpUpstream::Http3(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http3PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH3H3;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::buffered::serve_h3(&req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http3PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH3H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h3(&req, responder, upstream, plan).await,
                    PIPE,
                )
            }
            Http3PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH3H3;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::client_stream::serve_h3(&req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http3PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH3H3;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h3(&req, responder, upstream, plan).await,
                    PIPE,
                )
            }
        },
        HttpUpstream::Http2(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http2PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH3H2;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::buffered::serve_h2(&mut req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http2PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH3H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h2(&mut req, responder, upstream, plan).await,
                    PIPE,
                )
            }
            Http2PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH3H2;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::client_stream::serve_h2(&mut req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http2PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH3H2;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h2(&mut req, responder, upstream, plan).await,
                    PIPE,
                )
            }
        },
        HttpUpstream::Http1(upstream) => match upstream.strategy.effective(has_upload_body, is_sse)
        {
            Http1PipeStrategy::Buffered => {
                const PIPE: PipeKind = PipeKind::BufferedH3H1;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::buffered::serve_h1(&mut req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http1PipeStrategy::ServerStream => {
                const PIPE: PipeKind = PipeKind::ServerStreamH3H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::server_stream::serve_h1(&mut req, responder, upstream, plan).await,
                    PIPE,
                )
            }
            Http1PipeStrategy::ClientStream => {
                const PIPE: PipeKind = PipeKind::ClientStreamH3H1;
                global_metrics().record_stream_start(PIPE);
                let (mut resp, upstream_addr, completion) =
                    pipe::client_stream::serve_h1(&mut req, upstream).await;
                if let Some(post_hooks) = &plan.post_response_hooks {
                    velda_plugin::run_post_response_plan(
                        &plan.arena,
                        post_hooks,
                        &req.state,
                        &req.uri,
                        &req.headers,
                        &mut resp,
                    )
                    .await;
                }
                let status_code = resp.status.as_u16();
                let bytes_tx = resp.body.len() as u64;
                let _ = responder.send_response(resp).await;
                (
                    PipeOutcome::http(
                        status_code,
                        req.body.len() as u64,
                        bytes_tx,
                        upstream_addr,
                        completion,
                    ),
                    PIPE,
                )
            }
            Http1PipeStrategy::Duplex => {
                const PIPE: PipeKind = PipeKind::DuplexH3H1;
                global_metrics().record_stream_start(PIPE);
                (
                    pipe::duplex::serve_h1(&mut req, responder, upstream, plan).await,
                    PIPE,
                )
            }
        },
    };

    let duration_ns = velda_core::clock::now_unix_nanos().saturating_sub(ingress_nanos);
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
            request_id: velda_core::request_id::entropy(req.state.request_id),
            ingress_time_nanos: ingress_nanos,
            duration_ns,
            peer_ip: req.state.client_ip,
            bytes_rx: outcome.bytes_rx.min(u32::MAX as u64) as u32,
            bytes_tx: outcome.bytes_tx.min(u32::MAX as u64) as u32,
            upstream_ip,
            upstream_port,
            status_code: outcome.status_code,
            route_id: route.id,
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
