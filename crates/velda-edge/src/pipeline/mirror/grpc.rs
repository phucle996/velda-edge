use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use http::{Uri, Version};
use tokio::sync::mpsc;
use velda_core::{Body, HeaderWorkspace, HttpMethod, L7Request};
use velda_grpc::config::GrpcConfig;
use velda_http2::server::request::{Http2ServerRequestHead, Http2StreamReceiver};

use super::{MIRROR_STREAM_QUEUE_CAP, MIRROR_TIMEOUT, TeeMsg, TeeRx};
use crate::upstream::{GrpcTcpUpstream, GrpcUdpUpstream, GrpcUpstream};

#[cold]
#[inline(never)]
pub(in crate::pipeline) fn attach_grpc_tcp_mirror(
    receiver: &mut Http2StreamReceiver,
    req_head: &Http2ServerRequestHead,
    upstream: &Arc<GrpcUpstream>,
) {
    if receiver.is_end_stream() {
        dispatch_grpc_mirror(
            Arc::clone(upstream),
            req_head.method,
            req_head.uri.clone(),
            req_head.headers.clone(),
            Body::Empty,
        );
        return;
    }

    let (tx, rx) = mpsc::channel(MIRROR_STREAM_QUEUE_CAP);
    let dispatched = match upstream.as_ref() {
        GrpcUpstream::Tcp(u) => velda_plugin::try_dispatch_shadow(velda_plugin::Task {
            name: "mirror_grpc_stream",
            task_weight: 1,
            fut: stream_grpc_tcp_mirror(
                Arc::clone(u),
                req_head.method,
                req_head.uri.clone(),
                req_head.headers.clone(),
                TeeRx::Http2(rx),
            ),
        })
        .is_ok(),
        GrpcUpstream::Udp(u) => velda_plugin::try_dispatch_shadow(velda_plugin::Task {
            name: "mirror_grpc_stream",
            task_weight: 1,
            fut: stream_grpc_udp_mirror(
                Arc::clone(u),
                req_head.method,
                req_head.uri.clone(),
                req_head.headers.clone(),
                TeeRx::Http2(rx),
            ),
        })
        .is_ok(),
        GrpcUpstream::Rdma(_) => false,
    };
    if dispatched {
        receiver.attach_tee(tx);
    }
}

#[cold]
#[inline(never)]
pub(in crate::pipeline) fn dispatch_grpc_mirror(
    upstream: Arc<GrpcUpstream>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderWorkspace,
    body: Body,
) {
    match upstream.as_ref() {
        GrpcUpstream::Tcp(u) => {
            let u = Arc::clone(u);
            let _ = velda_plugin::try_dispatch_shadow(velda_plugin::Task {
                name: "mirror_grpc_tcp_buffered",
                task_weight: 1,
                fut: async move {
                    let _ = tokio::time::timeout(
                        MIRROR_TIMEOUT,
                        send_grpc_tcp_mirror(u, method, uri, headers, body),
                    )
                    .await;
                },
            });
        }
        GrpcUpstream::Udp(u) => {
            let u = Arc::clone(u);
            let _ = velda_plugin::try_dispatch_shadow(velda_plugin::Task {
                name: "mirror_grpc_udp_buffered",
                task_weight: 1,
                fut: async move {
                    let _ = tokio::time::timeout(
                        MIRROR_TIMEOUT,
                        send_grpc_udp_mirror(u, method, uri, headers, body),
                    )
                    .await;
                },
            });
        }
        GrpcUpstream::Rdma(_) => {}
    }
}

async fn send_grpc_tcp_mirror(
    u: Arc<GrpcTcpUpstream>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderWorkspace,
    body: Body,
) {
    let cfg = GrpcConfig::auto();
    let Ok(connector) = u.acquire(&cfg).await else {
        return;
    };
    let has_body = !body.is_empty();
    if let Ok((resp_fut, mut send_stream)) =
        connector.open_stream(method, uri, headers, !has_body).await
    {
        if has_body {
            let _ = send_stream.send_chunk(body.to_bytes(), true).await;
        }
        if let Ok(mut resp) = resp_fut.await {
            while let Ok(Some(_)) = resp.body.recv_chunk().await {}
            let _ = resp.body.trailers().await;
        }
    }
}

async fn send_grpc_udp_mirror(
    u: Arc<GrpcUdpUpstream>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderWorkspace,
    body: Body,
) {
    let cfg = GrpcConfig::auto();
    let Ok(client) = u.acquire(&cfg).await else {
        return;
    };
    let l7_req = L7Request::new(method, uri, Version::HTTP_3, headers, body);
    let _ = client.send_request(&l7_req).await;
}

async fn stream_grpc_tcp_mirror(
    u: Arc<GrpcTcpUpstream>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderWorkspace,
    mut rx: TeeRx,
) {
    let cfg = GrpcConfig::auto();
    let Ok(Ok(connector)) = tokio::time::timeout(MIRROR_TIMEOUT, u.acquire(&cfg)).await else {
        return;
    };
    let Ok(Ok((resp_fut, mut send_stream))) = tokio::time::timeout(
        MIRROR_TIMEOUT,
        connector.open_stream(method, uri, headers, false),
    )
    .await
    else {
        return;
    };

    let mut clean_eof = false;
    while let Some(msg) = rx.recv().await {
        match msg {
            TeeMsg::Data(chunk) => {
                if !chunk.is_empty()
                    && !matches!(
                        tokio::time::timeout(MIRROR_TIMEOUT, send_stream.send_chunk(chunk, false),)
                            .await,
                        Ok(Ok(()))
                    )
                {
                    return;
                }
            }
            TeeMsg::Trailers(trailers) => {
                clean_eof = send_stream.send_trailers(trailers).is_ok();
                break;
            }
            TeeMsg::End => {
                clean_eof = matches!(
                    tokio::time::timeout(
                        MIRROR_TIMEOUT,
                        send_stream.send_chunk(Bytes::new(), true),
                    )
                    .await,
                    Ok(Ok(()))
                );
                break;
            }
        }
    }

    if !clean_eof {
        return;
    }

    if let Ok(Ok(mut resp)) = tokio::time::timeout(MIRROR_TIMEOUT, resp_fut).await {
        let _ = tokio::time::timeout(MIRROR_TIMEOUT, async {
            while let Ok(Some(_)) = resp.body.recv_chunk().await {}
            let _ = resp.body.trailers().await;
        })
        .await;
    }
}

async fn stream_grpc_udp_mirror(
    u: Arc<GrpcUdpUpstream>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderWorkspace,
    mut rx: TeeRx,
) {
    let mut acc = BytesMut::new();
    let mut clean_eof = false;
    while let Some(msg) = rx.recv().await {
        match msg {
            TeeMsg::Data(chunk) => acc.extend_from_slice(&chunk),
            TeeMsg::End | TeeMsg::Trailers(_) => {
                clean_eof = true;
                break;
            }
        }
    }
    if !clean_eof {
        return;
    }
    let cfg = GrpcConfig::auto();
    let Ok(Ok(client)) = tokio::time::timeout(MIRROR_TIMEOUT, u.acquire(&cfg)).await else {
        return;
    };
    let l7_req = L7Request::new(
        method,
        uri,
        Version::HTTP_3,
        headers,
        Body::Bytes(acc.freeze()),
    );
    let _ = tokio::time::timeout(MIRROR_TIMEOUT, client.send_request(&l7_req)).await;
}
