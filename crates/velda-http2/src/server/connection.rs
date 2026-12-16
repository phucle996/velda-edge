use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::{Bytes, BytesMut};
use http::StatusCode;
use http::header::HeaderValue;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Notify, mpsc};
use velda_core::L7Request;
use velda_core::memory::header::HeaderWorkspace;

use super::request::{Http2ServerRequest, Http2ServerRequestHead, Http2StreamReceiver};
use super::response::Http2Responder;
use crate::config::Http2Config;
use crate::outcome::Http2Outcome;
use crate::proto::frame::H2ErrorCode;
use crate::proto::hpack::{H2ForwardingAddrs, H2IngressEnrich};
use crate::proto::{H2Connection, H2Event, H2Role, write_pending_buf};

pub type Http2StreamingParts = (Http2ServerRequestHead, Http2StreamReceiver, Http2Responder);

#[derive(Debug)]
pub(crate) enum ServerBodyEvent {
    Data { payload: Bytes, end_stream: bool },
    Trailers(HeaderWorkspace),
}

pub(crate) enum ServerCmd {
    SendResponse {
        stream_id: u32,
        status: StatusCode,
        headers: HeaderWorkspace,
        body: Bytes,
        end_stream: bool,
        cancel_upload: bool,
    },
    SendEarlyError {
        stream_id: u32,
        status: StatusCode,
        request_id: Option<HeaderValue>,
        alt_svc: Option<HeaderValue>,
        cancel_upload: bool,
    },
    StartStreamResponse {
        stream_id: u32,
        status: StatusCode,
        headers: HeaderWorkspace,
        queued_send_bytes: Arc<AtomicUsize>,
        send_notify: Arc<Notify>,
        stream_closed: Arc<std::sync::atomic::AtomicBool>,
    },
    SendData {
        stream_id: u32,
        data: Bytes,
        end_stream: bool,
    },
    SendTrailers {
        stream_id: u32,
        trailers: HeaderWorkspace,
    },
    ReleaseRecvCapacity {
        stream_id: u32,
        bytes: u32,
    },
    ResetStream {
        stream_id: u32,
        code: H2ErrorCode,
    },
    GracefulShutdown,
}

struct ActiveServerStream {
    body_tx: Option<mpsc::UnboundedSender<Result<ServerBodyEvent, Http2Outcome>>>,
    queued_send_bytes: Option<Arc<AtomicUsize>>,
    send_notify: Option<Arc<Notify>>,
    stream_closed: Option<Arc<std::sync::atomic::AtomicBool>>,
}

pub struct Http2ServerConnection {
    accept_rx: mpsc::UnboundedReceiver<Result<Http2StreamingParts, Http2Outcome>>,
    cmd_tx: mpsc::UnboundedSender<ServerCmd>,
    pub config: Arc<Http2Config>,
}

impl Http2ServerConnection {
    pub async fn handshake<IO>(
        stream: IO,
        config: impl Into<Arc<Http2Config>>,
    ) -> Result<Self, Http2Outcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self::handshake_internal(stream, config.into(), None).await
    }

    pub async fn handshake_with_forwarding<IO>(
        stream: IO,
        config: impl Into<Arc<Http2Config>>,
        forwarding: H2ForwardingAddrs,
    ) -> Result<Self, Http2Outcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self::handshake_internal(stream, config.into(), Some(forwarding)).await
    }

    async fn handshake_internal<IO>(
        stream: IO,
        config: Arc<Http2Config>,
        forwarding: Option<H2ForwardingAddrs>,
    ) -> Result<Self, Http2Outcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut conn = H2Connection::new(H2Role::Server, *config);
        let (rd, mut wr) = tokio::io::split(stream);

        let initial_out = conn.take_outbound();
        if !initial_out.is_empty() {
            wr.write_all(&initial_out).await.map_err(Http2Outcome::Io)?;
            wr.flush().await.map_err(Http2Outcome::Io)?;
        }

        let (accept_tx, accept_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let driver_cmd_tx = cmd_tx.clone();
        let driver_cfg = *config;

        tokio::spawn(async move {
            run_server_driver(
                conn,
                rd,
                wr,
                accept_tx,
                cmd_rx,
                driver_cmd_tx,
                driver_cfg,
                forwarding,
            )
            .await;
        });

        Ok(Self {
            accept_rx,
            cmd_tx,
            config,
        })
    }

    #[inline]
    pub fn graceful_shutdown(&mut self) {
        let _ = self.cmd_tx.send(ServerCmd::GracefulShutdown);
    }

    #[inline]
    pub fn try_accept_streaming_request(
        &mut self,
    ) -> Option<Result<Option<Http2StreamingParts>, Http2Outcome>> {
        match self.accept_rx.try_recv() {
            Ok(Ok(parts)) => Some(Ok(Some(parts))),
            Ok(Err(e)) => Some(Err(e)),
            Err(mpsc::error::TryRecvError::Disconnected) => Some(Ok(None)),
            Err(mpsc::error::TryRecvError::Empty) => None,
        }
    }

    pub async fn accept_streaming_request(
        &mut self,
    ) -> Result<Option<Http2StreamingParts>, Http2Outcome> {
        match self.accept_rx.recv().await {
            Some(Ok(parts)) => Ok(Some(parts)),
            Some(Err(e)) => Err(e),
            None => Ok(None),
        }
    }

    pub async fn accept_h2_request(
        &mut self,
    ) -> Result<Option<(Http2ServerRequest, Http2Responder)>, Http2Outcome> {
        let Some((head, mut receiver, responder)) = self.accept_streaming_request().await? else {
            return Ok(None);
        };
        let body = receiver.consume_all().await?;
        Ok(Some((Http2ServerRequest::new(head, body), responder)))
    }

    pub async fn accept_request(
        &mut self,
    ) -> Result<Option<(L7Request, Http2Responder)>, Http2Outcome> {
        let opt = self.accept_h2_request().await?;
        Ok(opt.map(|(req, responder)| (req.into_l7_request(), responder)))
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_server_driver<IO>(
    mut conn: H2Connection,
    mut rd: tokio::io::ReadHalf<IO>,
    mut wr: tokio::io::WriteHalf<IO>,
    accept_tx: mpsc::UnboundedSender<Result<Http2StreamingParts, Http2Outcome>>,
    mut cmd_rx: mpsc::UnboundedReceiver<ServerCmd>,
    cmd_tx: mpsc::UnboundedSender<ServerCmd>,
    config: Http2Config,
    forwarding: Option<H2ForwardingAddrs>,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut streams: HashMap<u32, ActiveServerStream> = HashMap::new();
    let mut read_buf = vec![0u8; 32 * 1024];
    let mut write_buf = BytesMut::with_capacity(16 * 1024);
    let mut events: Vec<H2Event> = Vec::with_capacity(32);
    let max_write_buf = config
        .max_send_buffer_size
        .max(1024 * 1024)
        .saturating_mul(4);
    let mut stream_ids_meta: HashMap<u32, (u128, u64, HeaderValue)> = HashMap::new();

    loop {
        conn.drain_outbound_into(&mut write_buf);
        if write_buf.len() > max_write_buf {
            break;
        }

        if write_buf.is_empty()
            && ((conn.is_draining() && conn.active_stream_count() == 0)
                || (accept_tx.is_closed() && streams.is_empty() && conn.active_stream_count() == 0))
        {
            break;
        }

        tokio::select! {
            biased;

            write_res = write_pending_buf(&mut wr, &mut write_buf), if !write_buf.is_empty() => {
                if write_res.is_err() {
                    break;
                }
            }

            read_res = rd.read(&mut read_buf), if write_buf.len() < max_write_buf => {
                match read_res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let res = conn.feed_bytes_ingress_into(&read_buf[..n], &mut events, |sid| {
                            let ingress_nanos = velda_core::clock::now_unix_nanos();
                            let (req_id, req_id_hdr) = velda_core::request_id::next_request_id(ingress_nanos);
                            stream_ids_meta.insert(sid, (req_id, ingress_nanos, req_id_hdr.clone()));
                            H2IngressEnrich {
                                request_id: req_id_hdr,
                                forwarding,
                            }
                        });
                        match res {
                            Ok(()) => {
                                dispatch_server_events(
                                    &mut events,
                                    &mut conn,
                                    &mut streams,
                                    &mut stream_ids_meta,
                                    &accept_tx,
                                    &cmd_tx,
                                    &config,
                                );
                            }
                            Err(proto_err) => {
                                conn.drain_outbound_into(&mut write_buf);
                                if !write_buf.is_empty() {
                                    let _ = wr.write_all(&write_buf).await;
                                }
                                let err = Http2Outcome::Protocol(proto_err);
                                fail_all_server_streams(&mut streams, &err);
                                let _ = accept_tx.send(Err(err));
                                return;
                            }
                        }
                    }
                }
            }

            cmd_opt = cmd_rx.recv() => {
                let Some(first) = cmd_opt else {
                    break;
                };
                handle_server_cmd(first, &mut conn, &mut streams);
                for _ in 0..64 {
                    match cmd_rx.try_recv() {
                        Ok(cmd) => handle_server_cmd(cmd, &mut conn, &mut streams),
                        Err(_) => break,
                    }
                }
            }
        }
    }

    if !write_buf.is_empty() {
        let _ = wr.write_all(&write_buf).await;
        let _ = wr.flush().await;
    }
    fail_all_server_streams(&mut streams, &Http2Outcome::ConnectionClosed);
}

fn dispatch_server_events(
    events: &mut Vec<H2Event>,
    conn: &mut H2Connection,
    streams: &mut HashMap<u32, ActiveServerStream>,
    meta_map: &mut HashMap<u32, (u128, u64, HeaderValue)>,
    accept_tx: &mpsc::UnboundedSender<Result<Http2StreamingParts, Http2Outcome>>,
    cmd_tx: &mpsc::UnboundedSender<ServerCmd>,
    config: &Http2Config,
) {
    let max_send_buf = config.max_send_buffer_size.max(64 * 1024);
    let mut iter = events.drain(..).peekable();
    while let Some(ev) = iter.next() {
        match ev {
            H2Event::RequestHeaders {
                stream_id,
                decoded,
                end_stream,
            } => {
                let method = decoded.method.unwrap_or(velda_core::HttpMethod::Get);
                let uri = decoded.uri.unwrap_or_else(|| http::Uri::from_static("/"));
                let mut head =
                    Http2ServerRequestHead::new(method, uri, decoded.headers, Some(stream_id));
                head.wire_traits = decoded.wire_traits;
                let mut req_id_hdr = None;
                if let Some((req_id, ingress_nanos, hdr)) = meta_map.remove(&stream_id) {
                    head.request_id = req_id;
                    head.ingress_time_nanos = ingress_nanos;
                    req_id_hdr = Some(hdr);
                }

                let (body_rx, eof, inline_body, bytes_received) = if end_stream {
                    (None, true, None, 0)
                } else if matches!(
                    iter.peek(),
                    Some(H2Event::Data {
                        stream_id: sid2,
                        end_stream: true,
                        ..
                    }) if *sid2 == stream_id
                ) {
                    if let Some(H2Event::Data { payload, .. }) = iter.next() {
                        let plen = payload.len();
                        if plen > 0 {
                            conn.release_recv_capacity(stream_id, plen as u32);
                        }
                        if plen > config.max_body_size {
                            let (body_tx, body_rx) = mpsc::unbounded_channel();
                            let _ = body_tx.send(Err(Http2Outcome::PayloadTooLarge(plen)));
                            (Some(body_rx), false, None, 0)
                        } else {
                            let inline = (!payload.is_empty()).then_some(payload);
                            (None, true, inline, plen)
                        }
                    } else {
                        (None, true, None, 0)
                    }
                } else {
                    let (body_tx, body_rx) = mpsc::unbounded_channel();
                    streams.insert(
                        stream_id,
                        ActiveServerStream {
                            body_tx: Some(body_tx),
                            queued_send_bytes: None,
                            send_notify: None,
                            stream_closed: None,
                        },
                    );
                    (Some(body_rx), false, None, 0)
                };

                let receiver = Http2StreamReceiver {
                    stream_id,
                    body_rx,
                    cmd_tx: cmd_tx.clone(),
                    max_body_size: config.max_body_size,
                    bytes_received,
                    eof,
                    trailers: None,
                    tee_tx: None,
                    inline_body,
                    prebuffered_body: None,
                };
                let responder = Http2Responder {
                    cmd_tx: cmd_tx.clone(),
                    max_send_buffer_size: max_send_buf,
                    stream_id,
                    request_id: req_id_hdr,
                    last_status: 0,
                    last_bytes_tx: 0,
                };
                let _ = accept_tx.send(Ok((head, receiver, responder)));
            }
            H2Event::Data {
                stream_id,
                payload,
                end_stream,
            } => {
                if let Some(st) = streams.get(&stream_id) {
                    if let Some(ref body_tx) = st.body_tx {
                        let _ = body_tx.send(Ok(ServerBodyEvent::Data {
                            payload,
                            end_stream,
                        }));
                    }
                    if end_stream && st.queued_send_bytes.is_none() {
                        streams.remove(&stream_id);
                    }
                }
            }
            H2Event::Trailers {
                stream_id,
                trailers,
            } => {
                if let Some(st) = streams.get(&stream_id) {
                    if let Some(ref body_tx) = st.body_tx {
                        let _ = body_tx.send(Ok(ServerBodyEvent::Trailers(trailers)));
                    }
                    if st.queued_send_bytes.is_none() {
                        streams.remove(&stream_id);
                    }
                }
            }
            H2Event::StreamReset {
                stream_id,
                error_code,
            } => {
                if let Some(st) = streams.remove(&stream_id) {
                    if let Some(ref body_tx) = st.body_tx {
                        let _ = body_tx.send(Err(Http2Outcome::StreamReset(error_code)));
                    }
                    if let Some(closed) = st.stream_closed {
                        closed.store(true, Ordering::Release);
                    }
                    if let Some(notify) = st.send_notify {
                        notify.notify_waiters();
                    }
                }
            }
            H2Event::GoAway { .. } | H2Event::ResponseHeaders { .. } => {}
        }
    }
}

fn handle_server_cmd(
    cmd: ServerCmd,
    conn: &mut H2Connection,
    streams: &mut HashMap<u32, ActiveServerStream>,
) {
    match cmd {
        ServerCmd::SendResponse {
            stream_id,
            status,
            headers,
            body,
            end_stream,
            cancel_upload,
        } => {
            let has_body = !body.is_empty();
            let head_end = end_stream && !has_body;
            let _ = conn.send_response(stream_id, status, &headers, head_end);
            if has_body {
                let _ = conn.send_data(stream_id, body, end_stream);
            }
            if cancel_upload {
                conn.send_reset(stream_id, H2ErrorCode::NO_ERROR);
                streams.remove(&stream_id);
            } else if end_stream {
                streams.remove(&stream_id);
            }
        }
        ServerCmd::SendEarlyError {
            stream_id,
            status,
            request_id,
            alt_svc,
            cancel_upload,
        } => {
            let preencoded = super::early_response::precompiled_early_hpack(status);
            let _ = conn.send_stateless_early_response(
                stream_id,
                status,
                preencoded,
                request_id.as_ref().map(|v| v.as_bytes()),
                alt_svc.as_ref().map(|v| v.as_bytes()),
            );
            if cancel_upload {
                conn.send_reset(stream_id, H2ErrorCode::NO_ERROR);
            }
            streams.remove(&stream_id);
        }
        ServerCmd::StartStreamResponse {
            stream_id,
            status,
            headers,
            queued_send_bytes,
            send_notify,
            stream_closed,
        } => {
            if conn
                .send_response(stream_id, status, &headers, false)
                .is_err()
            {
                stream_closed.store(true, Ordering::Release);
                send_notify.notify_waiters();
                streams.remove(&stream_id);
                return;
            }
            if let Some(st) = streams.get_mut(&stream_id) {
                st.queued_send_bytes = Some(queued_send_bytes);
                st.send_notify = Some(send_notify);
                st.stream_closed = Some(stream_closed);
            } else {
                streams.insert(
                    stream_id,
                    ActiveServerStream {
                        body_tx: None,
                        queued_send_bytes: Some(queued_send_bytes),
                        send_notify: Some(send_notify),
                        stream_closed: Some(stream_closed),
                    },
                );
            }
        }
        ServerCmd::SendData {
            stream_id,
            data,
            end_stream,
        } => {
            let len = data.len();
            let _ = conn.send_data(stream_id, data, end_stream);
            if let Some(st) = streams.get(&stream_id)
                && let Some(q) = &st.queued_send_bytes
            {
                q.fetch_sub(len, Ordering::AcqRel);
                if let Some(n) = &st.send_notify {
                    n.notify_one();
                }
            }
            if end_stream {
                streams.remove(&stream_id);
            }
        }
        ServerCmd::SendTrailers {
            stream_id,
            trailers,
        } => {
            let _ = conn.send_trailers(stream_id, &trailers);
            streams.remove(&stream_id);
        }
        ServerCmd::ReleaseRecvCapacity { stream_id, bytes } => {
            conn.release_recv_capacity(stream_id, bytes);
        }
        ServerCmd::ResetStream { stream_id, code } => {
            conn.send_reset(stream_id, code);
            if let Some(st) = streams.remove(&stream_id) {
                if let Some(closed) = st.stream_closed {
                    closed.store(true, Ordering::Release);
                }
                if let Some(n) = st.send_notify {
                    n.notify_waiters();
                }
            }
        }
        ServerCmd::GracefulShutdown => {
            conn.initiate_graceful_shutdown();
        }
    }
}

fn fail_all_server_streams(streams: &mut HashMap<u32, ActiveServerStream>, err: &Http2Outcome) {
    let msg = err.to_string();
    for (_sid, st) in streams.drain() {
        let cloned = match err {
            Http2Outcome::StreamReset(c) => Http2Outcome::StreamReset(*c),
            Http2Outcome::Protocol(p) => Http2Outcome::Protocol(p.clone()),
            _ => Http2Outcome::Parse(msg.clone()),
        };
        if let Some(ref body_tx) = st.body_tx {
            let _ = body_tx.send(Err(cloned));
        }
        if let Some(closed) = st.stream_closed {
            closed.store(true, Ordering::Release);
        }
        if let Some(n) = st.send_notify {
            n.notify_waiters();
        }
    }
}
