use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use http::{StatusCode, Version};
use quinn_proto::{Dir, Endpoint, Event, StreamEvent, StreamId};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use velda_core::{Body, HeaderWorkspace, L7Request, L7Response};

use crate::outcome::GrpcOutcome;
use crate::udp::wire::{
    UdpFrame, decode_qpack, decode_udp_frame, encode_qpack_request, encode_udp_frame,
};

#[allow(clippy::large_enum_variant)]
pub(crate) enum ClientCommand {
    SendRequest {
        request: L7Request,
        reply_tx: oneshot::Sender<Result<L7Response, GrpcOutcome>>,
    },
    Close,
}

struct ActiveStreamSlot {
    reply_tx: oneshot::Sender<Result<L7Response, GrpcOutcome>>,
    headers: Option<(Option<StatusCode>, HeaderWorkspace)>,
    raw_buf: BytesMut,
    data_payload: BytesMut,
}

async fn flush_conn_transmits(
    conn: &mut quinn_proto::Connection,
    socket: &UdpSocket,
    transmit_buf: &mut Vec<u8>,
) {
    transmit_buf.clear();
    while let Some(transmit) = conn.poll_transmit(Instant::now(), 1, transmit_buf) {
        if transmit.size > 0 {
            let _ = socket
                .send_to(&transmit_buf[..transmit.size], transmit.destination)
                .await;
        }
        transmit_buf.clear();
    }
}

pub(crate) async fn run_client_driver(
    socket: Arc<UdpSocket>,
    mut endpoint: Endpoint,
    mut conn: quinn_proto::Connection,
    mut command_rx: mpsc::Receiver<ClientCommand>,
    max_message_size: usize,
) {
    let mut streams: HashMap<StreamId, ActiveStreamSlot> = HashMap::with_capacity(64);
    let mut transmit_buf = Vec::with_capacity(65535);
    let mut socket_recv_buf = vec![0u8; 65535];
    let mut chunk_scratch_buf = Vec::with_capacity(65536);
    let mut cancelled_streams_buf = Vec::with_capacity(32);
    let mut resp_buf = Vec::with_capacity(2048);

    loop {
        flush_conn_transmits(&mut conn, &socket, &mut transmit_buf).await;

        let now = Instant::now();
        let sleep_duration = match conn.poll_timeout() {
            Some(deadline) if deadline <= now => Duration::from_millis(0),
            Some(deadline) => deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(100)),
            None => Duration::from_millis(100),
        };

        tokio::select! {
            cmd_opt = command_rx.recv() => {
                match cmd_opt {
                    Some(ClientCommand::SendRequest { request, reply_tx }) => {
                        let Some(stream_id) = conn.streams().open(Dir::Bi) else {
                            let _ = reply_tx.send(Err(GrpcOutcome::Protocol(
                                "No bidirectional streams available on QUIC connection".into(),
                            )));
                            continue;
                        };

                        let mut header_buf = BytesMut::new();
                        encode_qpack_request(
                            &request.method,
                            &request.uri,
                            &request.headers,
                            &mut header_buf,
                        );

                        let mut send_buf = BytesMut::new();
                        encode_udp_frame(&UdpFrame::Headers(header_buf.freeze()), &mut send_buf);

                        let b = request.body.as_slice();
                        if !b.is_empty() {
                            crate::udp::wire::encode_varint(0x00, &mut send_buf);
                            crate::udp::wire::encode_varint(b.len() as u64, &mut send_buf);
                            send_buf.extend_from_slice(b);
                        }

                        let mut written = 0;
                        let mut write_err = None;
                        while written < send_buf.len() {
                            match conn.send_stream(stream_id).write(&send_buf[written..]) {
                                Ok(n) if n > 0 => written += n,
                                Ok(_) => break,
                                Err(e) => {
                                    write_err = Some(e);
                                    break;
                                }
                            }
                        }

                        if let Some(e) = write_err {
                            let _ = reply_tx.send(Err(GrpcOutcome::Internal(format!(
                                "Failed to write to stream: {e}"
                            ))));
                            continue;
                        }

                        let _ = conn.send_stream(stream_id).finish();
                        streams.insert(
                            stream_id,
                            ActiveStreamSlot {
                                reply_tx,
                                headers: None,
                                raw_buf: BytesMut::new(),
                                data_payload: BytesMut::new(),
                            },
                        );
                        flush_conn_transmits(&mut conn, &socket, &mut transmit_buf).await;
                    }
                    Some(ClientCommand::Close) | None => {
                        conn.close(
                            Instant::now(),
                            quinn_proto::VarInt::from_u32(0),
                            bytes::Bytes::from_static(b"client closed"),
                        );
                        flush_conn_transmits(&mut conn, &socket, &mut transmit_buf).await;
                        break;
                    }
                }
            }

            recv_res = socket.recv_from(&mut socket_recv_buf) => {
                match recv_res {
                    Ok((len, from_addr)) => {
                        let now = Instant::now();
                        let payload = BytesMut::from(&socket_recv_buf[..len]);
                        resp_buf.clear();
                        if let Some(quinn_proto::DatagramEvent::ConnectionEvent(_, ce)) =
                            endpoint.handle(now, from_addr, None, None, payload, &mut resp_buf)
                        {
                            conn.handle_event(ce);
                        }
                        if !resp_buf.is_empty() {
                            let _ = socket.send_to(&resp_buf, from_addr).await;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "QUIC client UDP socket read error");
                    }
                }
            }

            _ = tokio::time::sleep(sleep_duration) => {
                let now = Instant::now();
                if let Some(deadline) = conn.poll_timeout() && deadline <= now {
                    conn.handle_timeout(now);
                }
            }
        }

        cancelled_streams_buf.clear();
        for (&id, slot) in streams.iter() {
            if slot.reply_tx.is_closed() {
                cancelled_streams_buf.push(id);
            }
        }

        for id in cancelled_streams_buf.drain(..) {
            streams.remove(&id);
            let _ = conn
                .send_stream(id)
                .reset(quinn_proto::VarInt::from_u32(0x10c));
            let _ = conn
                .recv_stream(id)
                .stop(quinn_proto::VarInt::from_u32(0x10c));
        }

        while let Some(event) = conn.poll() {
            match event {
                Event::Stream(StreamEvent::Readable { id }) => {
                    if id.dir() == Dir::Uni {
                        if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
                            while let Some(_chunk) = chunks.next(65535).ok().flatten() {}
                        }
                        continue;
                    }

                    let Some(current_raw_len) = streams.get(&id).map(|s| s.raw_buf.len()) else {
                        if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
                            while let Some(_chunk) = chunks.next(65535).ok().flatten() {}
                            let _ = chunks.finalize();
                        }
                        continue;
                    };

                    let mut payload_too_large = false;
                    let mut stream_reset_err = None;
                    chunk_scratch_buf.clear();

                    if let Ok(mut chunks) = conn.recv_stream(id).read(true) {
                        loop {
                            match chunks.next(65535) {
                                Ok(Some(chunk)) => {
                                    if current_raw_len + chunk_scratch_buf.len() + chunk.bytes.len()
                                        > max_message_size + 65536
                                    {
                                        payload_too_large = true;
                                        break;
                                    }
                                    chunk_scratch_buf.extend_from_slice(&chunk.bytes);
                                }
                                Ok(None) => break,
                                Err(quinn_proto::ReadError::Blocked) => break,
                                Err(quinn_proto::ReadError::Reset(err)) => {
                                    stream_reset_err = Some(err.to_string());
                                    break;
                                }
                            }
                        }
                        let _ = chunks.finalize();
                    }

                    if let Some(err) = stream_reset_err {
                        if let Some(slot) = streams.remove(&id) {
                            let _ = slot.reply_tx.send(Err(GrpcOutcome::Internal(format!(
                                "Stream reset by peer: {err}"
                            ))));
                        }
                        continue;
                    }

                    if payload_too_large {
                        let _ = conn
                            .recv_stream(id)
                            .stop(quinn_proto::VarInt::from_u32(0x10e));
                        if let Some(slot) = streams.remove(&id) {
                            let _ = slot
                                .reply_tx
                                .send(Err(GrpcOutcome::PayloadTooLarge(max_message_size + 1)));
                        }
                        continue;
                    }

                    if let Some(slot) = streams.get_mut(&id) {
                        slot.raw_buf.extend_from_slice(&chunk_scratch_buf);

                        while let Ok(Some(frame)) = decode_udp_frame(&mut slot.raw_buf) {
                            match frame {
                                UdpFrame::Headers(header_bytes) => {
                                    if let Ok(decoded) = decode_qpack(&header_bytes) {
                                        slot.headers = Some((decoded.status, decoded.headers));
                                    }
                                }
                                UdpFrame::Data(data_bytes) => {
                                    slot.data_payload.extend_from_slice(&data_bytes);
                                }
                                _ => {}
                            }
                        }
                    }
                }

                Event::Stream(StreamEvent::Finished { id }) => {
                    if let Some(slot) = streams.remove(&id) {
                        let (status, headers) = slot
                            .headers
                            .unwrap_or_else(|| (Some(StatusCode::OK), HeaderWorkspace::empty(0)));
                        let resp = L7Response::new(
                            status.unwrap_or(StatusCode::OK),
                            Version::HTTP_3,
                            headers,
                            Body::Bytes(slot.data_payload.freeze()),
                        );
                        let _ = slot.reply_tx.send(Ok(resp));
                    }
                }

                Event::ConnectionLost { reason } => {
                    tracing::warn!(reason = %reason, "Upstream gRPC QUIC connection terminated");
                    for (_, slot) in streams.drain() {
                        let _ = slot.reply_tx.send(Err(GrpcOutcome::Protocol(format!(
                            "QUIC connection lost: {reason}"
                        ))));
                    }
                    return;
                }

                _ => {}
            }
        }

        if conn.is_drained() {
            break;
        }
    }
}
