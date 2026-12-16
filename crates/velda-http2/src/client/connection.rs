use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};

use bytes::{Bytes, BytesMut};
use http::{StatusCode, Uri};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Notify, mpsc, oneshot};
use velda_core::memory::header::HeaderWorkspace;

use crate::config::Http2Config;
use crate::outcome::Http2Outcome;
use crate::proto::frame::H2ErrorCode;
use crate::proto::{H2Connection, H2Event, H2Role, write_pending_buf};

#[derive(Debug)]
enum BodyEvent {
    Data(Bytes),
    Trailers(HeaderWorkspace),
}

type ClientHeadAck = (
    u32,
    oneshot::Receiver<Result<Http2ClientResponse, Http2Outcome>>,
    Uri,
    HeaderWorkspace,
);
type ClientHeadReply = Result<ClientHeadAck, (Http2Outcome, Uri, HeaderWorkspace)>;
type ClientBufferedReply =
    Result<(Http2ClientResponse, Uri, HeaderWorkspace), (Http2Outcome, Uri, HeaderWorkspace)>;

enum ClientResponseTx {
    Streaming(oneshot::Sender<Result<Http2ClientResponse, Http2Outcome>>),
    Buffered {
        tx: oneshot::Sender<ClientBufferedReply>,
        uri: Uri,
        headers: HeaderWorkspace,
    },
}

impl ClientResponseTx {
    fn send_ok(self, resp: Http2ClientResponse) {
        match self {
            Self::Streaming(tx) => {
                let _ = tx.send(Ok(resp));
            }
            Self::Buffered { tx, uri, headers } => {
                let _ = tx.send(Ok((resp, uri, headers)));
            }
        }
    }

    fn send_err(self, err: Http2Outcome) {
        match self {
            Self::Streaming(tx) => {
                let _ = tx.send(Err(err));
            }
            Self::Buffered { tx, uri, headers } => {
                let _ = tx.send(Err((err, uri, headers)));
            }
        }
    }
}

enum ClientCmd {
    SendRequest {
        method: velda_core::HttpMethod,
        uri: Uri,
        headers: HeaderWorkspace,
        end_stream: bool,
        sid_tx: oneshot::Sender<ClientHeadReply>,
        queued_send_bytes: Option<Arc<AtomicUsize>>,
        send_notify: Option<Arc<Notify>>,
        stream_max_body: usize,
    },
    SendBufferedRequest {
        method: velda_core::HttpMethod,
        uri: Uri,
        headers: HeaderWorkspace,
        body: Option<Bytes>,
        resp_tx: oneshot::Sender<ClientBufferedReply>,
        stream_max_body: usize,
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
}

struct ActiveClientStream {
    head_tx: Option<ClientResponseTx>,
    body_tx: Option<mpsc::UnboundedSender<Result<BodyEvent, Http2Outcome>>>,
    cmd_tx: mpsc::UnboundedSender<ClientCmd>,
    queued_send_bytes: Option<Arc<AtomicUsize>>,
    send_notify: Option<Arc<Notify>>,
    max_body_size: usize,
}

#[derive(Clone, Debug)]
pub struct Http2Client {
    cmd_tx: mpsc::UnboundedSender<ClientCmd>,
    healthy: Arc<AtomicBool>,
    max_send_buffer_size: usize,
    default_max_body_size: usize,
}

impl Http2Client {
    pub async fn handshake<IO>(
        stream: IO,
        config: &Http2Config,
        driver_runtime: Option<&tokio::runtime::Handle>,
    ) -> Result<Self, Http2Outcome>
    where
        IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let mut conn = H2Connection::new(H2Role::Client, *config);
        let (rd, mut wr) = tokio::io::split(stream);

        let initial_out = conn.take_outbound();
        if !initial_out.is_empty() {
            wr.write_all(&initial_out).await.map_err(Http2Outcome::Io)?;
            wr.flush().await.map_err(Http2Outcome::Io)?;
        }

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let healthy = Arc::new(AtomicBool::new(true));
        let driver_healthy = Arc::clone(&healthy);
        let driver_cmd_tx = cmd_tx.clone();
        let max_send_buffer_size = config.max_send_buffer_size.max(64 * 1024);
        let default_max_body_size = config.max_body_size;

        let driver = async move {
            run_client_driver(conn, rd, wr, cmd_rx, driver_cmd_tx, driver_healthy).await;
        };
        if let Some(rt) = driver_runtime {
            rt.spawn(driver);
        } else {
            tokio::spawn(driver);
        }

        Ok(Self {
            cmd_tx,
            healthy,
            max_send_buffer_size,
            default_max_body_size,
        })
    }

    #[inline]
    pub fn is_healthy(&self) -> bool {
        !self.cmd_tx.is_closed() && self.healthy.load(Ordering::Acquire)
    }

    pub async fn send_request(
        &self,
        method: impl Into<velda_core::HttpMethod>,
        mut uri: Uri,
        mut headers: HeaderWorkspace,
        end_stream: bool,
    ) -> Result<(Http2ResponseFuture, Http2ClientSendStream), Http2Outcome> {
        self.send_request_reusable(method, &mut uri, &mut headers, end_stream)
            .await
    }

    pub async fn send_buffered_reusable(
        &self,
        method: impl Into<velda_core::HttpMethod>,
        uri: &mut Uri,
        headers: &mut HeaderWorkspace,
        body: Option<Bytes>,
    ) -> Result<Http2ClientResponse, Http2Outcome> {
        let method = method.into();
        if !self.is_healthy() {
            return Err(Http2Outcome::ConnectionClosed);
        }
        let (resp_tx, resp_rx) = oneshot::channel();
        let owned_uri = std::mem::take(uri);
        let owned_headers = std::mem::replace(headers, HeaderWorkspace::detached());
        if let Err(mpsc::error::SendError(ClientCmd::SendBufferedRequest {
            uri: returned_uri,
            headers: returned_headers,
            ..
        })) = self.cmd_tx.send(ClientCmd::SendBufferedRequest {
            method,
            uri: owned_uri,
            headers: owned_headers,
            body,
            resp_tx,
            stream_max_body: self.default_max_body_size,
        }) {
            *uri = returned_uri;
            *headers = returned_headers;
            return Err(Http2Outcome::ConnectionClosed);
        }

        match resp_rx.await {
            Ok(Ok((resp, returned_uri, returned_headers))) => {
                *uri = returned_uri;
                *headers = returned_headers;
                Ok(resp)
            }
            Ok(Err((err, returned_uri, returned_headers))) => {
                *uri = returned_uri;
                *headers = returned_headers;
                Err(err)
            }
            Err(_) => Err(Http2Outcome::ConnectionClosed),
        }
    }

    pub async fn send_request_reusable(
        &self,
        method: impl Into<velda_core::HttpMethod>,
        uri: &mut Uri,
        headers: &mut HeaderWorkspace,
        end_stream: bool,
    ) -> Result<(Http2ResponseFuture, Http2ClientSendStream), Http2Outcome> {
        let method = method.into();
        if !self.is_healthy() {
            return Err(Http2Outcome::ConnectionClosed);
        }
        let (sid_tx, sid_rx) = oneshot::channel();
        let (queued_send_bytes, send_notify) = if end_stream {
            (None, None)
        } else {
            (
                Some(Arc::new(AtomicUsize::new(0))),
                Some(Arc::new(Notify::new())),
            )
        };
        let owned_uri = std::mem::take(uri);
        let owned_headers = std::mem::replace(headers, HeaderWorkspace::detached());
        if let Err(mpsc::error::SendError(ClientCmd::SendRequest {
            uri: returned_uri,
            headers: returned_headers,
            ..
        })) = self.cmd_tx.send(ClientCmd::SendRequest {
            method,
            uri: owned_uri,
            headers: owned_headers,
            end_stream,
            sid_tx,
            queued_send_bytes: queued_send_bytes.clone(),
            send_notify: send_notify.clone(),
            stream_max_body: self.default_max_body_size,
        }) {
            *uri = returned_uri;
            *headers = returned_headers;
            return Err(Http2Outcome::ConnectionClosed);
        }

        let (stream_id, head_rx) = match sid_rx.await {
            Ok(Ok((stream_id, head_rx, returned_uri, returned_headers))) => {
                *uri = returned_uri;
                *headers = returned_headers;
                (stream_id, head_rx)
            }
            Ok(Err((err, returned_uri, returned_headers))) => {
                *uri = returned_uri;
                *headers = returned_headers;
                return Err(err);
            }
            Err(_) => return Err(Http2Outcome::ConnectionClosed),
        };

        let send_stream = Http2ClientSendStream {
            stream_id,
            cmd_tx: self.cmd_tx.clone(),
            queued_send_bytes,
            send_notify,
            max_send_buffer_size: self.max_send_buffer_size,
            finished: end_stream,
        };
        Ok((Http2ResponseFuture { rx: head_rx }, send_stream))
    }
}

pub struct Http2ResponseFuture {
    rx: oneshot::Receiver<Result<Http2ClientResponse, Http2Outcome>>,
}

impl Future for Http2ResponseFuture {
    type Output = Result<Http2ClientResponse, Http2Outcome>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match Pin::new(&mut self.rx).poll(cx) {
            Poll::Ready(Ok(res)) => Poll::Ready(res),
            Poll::Ready(Err(_)) => Poll::Ready(Err(Http2Outcome::ConnectionClosed)),
            Poll::Pending => Poll::Pending,
        }
    }
}

#[derive(Debug)]
pub struct Http2ClientResponse {
    pub status: StatusCode,
    pub headers: HeaderWorkspace,
    pub body: Http2ClientRecvStream,
}

#[derive(Debug)]
pub struct Http2ClientRecvStream {
    stream_id: u32,
    body_rx: Option<mpsc::UnboundedReceiver<Result<BodyEvent, Http2Outcome>>>,
    inline_body: Option<Bytes>,
    cmd_tx: mpsc::UnboundedSender<ClientCmd>,
    trailers: Option<Box<HeaderWorkspace>>,
    eof: bool,
    max_body_size: usize,
    bytes_received: usize,
}

impl Http2ClientRecvStream {
    #[inline]
    pub fn take_inline_eof(&mut self) -> Option<Bytes> {
        if self.eof {
            self.inline_body.take()
        } else {
            None
        }
    }

    pub async fn recv_chunk(&mut self) -> Result<Option<Bytes>, Http2Outcome> {
        if let Some(inline) = self.inline_body.take() {
            if inline.len() > self.max_body_size {
                self.eof = true;
                return Err(Http2Outcome::PayloadTooLarge(inline.len()));
            }
            return Ok(Some(inline));
        }
        if self.eof {
            return Ok(None);
        }
        let Some(body_rx) = self.body_rx.as_mut() else {
            self.eof = true;
            return Ok(None);
        };
        loop {
            match body_rx.recv().await {
                Some(Ok(BodyEvent::Data(chunk))) => {
                    let len = chunk.len();
                    if len > 0 {
                        self.bytes_received = self.bytes_received.saturating_add(len);
                        let _ = self.cmd_tx.send(ClientCmd::ReleaseRecvCapacity {
                            stream_id: self.stream_id,
                            bytes: len as u32,
                        });
                        if self.bytes_received > self.max_body_size {
                            self.eof = true;
                            return Err(Http2Outcome::PayloadTooLarge(self.bytes_received));
                        }
                        return Ok(Some(chunk));
                    }
                }
                Some(Ok(BodyEvent::Trailers(tr))) => {
                    self.trailers = Some(Box::new(tr));
                    self.eof = true;
                    return Ok(None);
                }
                Some(Err(e)) => {
                    self.eof = true;
                    return Err(e);
                }
                None => {
                    self.eof = true;
                    return Ok(None);
                }
            }
        }
    }

    #[inline]
    pub fn try_recv_chunk(&mut self) -> Result<Option<Option<Bytes>>, Http2Outcome> {
        if let Some(inline) = self.inline_body.take() {
            if inline.len() > self.max_body_size {
                self.eof = true;
                return Err(Http2Outcome::PayloadTooLarge(inline.len()));
            }
            return Ok(Some(Some(inline)));
        }
        if self.eof {
            return Ok(Some(None));
        }
        let Some(body_rx) = self.body_rx.as_mut() else {
            self.eof = true;
            return Ok(Some(None));
        };
        loop {
            match body_rx.try_recv() {
                Ok(Ok(BodyEvent::Data(chunk))) => {
                    let len = chunk.len();
                    if len > 0 {
                        self.bytes_received = self.bytes_received.saturating_add(len);
                        let _ = self.cmd_tx.send(ClientCmd::ReleaseRecvCapacity {
                            stream_id: self.stream_id,
                            bytes: len as u32,
                        });
                        if self.bytes_received > self.max_body_size {
                            self.eof = true;
                            return Err(Http2Outcome::PayloadTooLarge(self.bytes_received));
                        }
                        return Ok(Some(Some(chunk)));
                    }
                }
                Ok(Ok(BodyEvent::Trailers(tr))) => {
                    self.trailers = Some(Box::new(tr));
                    self.eof = true;
                    return Ok(Some(None));
                }
                Ok(Err(e)) => {
                    self.eof = true;
                    return Err(e);
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.eof = true;
                    return Ok(Some(None));
                }
                Err(mpsc::error::TryRecvError::Empty) => return Ok(None),
            }
        }
    }

    pub async fn consume_all(&mut self, max_bytes: usize) -> Result<Bytes, Http2Outcome> {
        self.max_body_size = max_bytes;
        if let Some(inline) = self.take_inline_eof() {
            if inline.len() > max_bytes {
                return Err(Http2Outcome::PayloadTooLarge(inline.len()));
            }
            return Ok(inline);
        }
        let mut out = BytesMut::new();
        while let Some(chunk) = self.recv_chunk().await? {
            out.extend_from_slice(&chunk);
        }
        Ok(out.freeze())
    }

    #[inline]
    pub fn take_trailers(&mut self) -> Option<HeaderWorkspace> {
        self.trailers.take().map(|b| *b)
    }

    pub async fn trailers(&mut self) -> Result<Option<HeaderWorkspace>, Http2Outcome> {
        if let Some(tr) = self.trailers.take() {
            return Ok(Some(*tr));
        }
        if self.eof {
            return Ok(None);
        }
        let Some(body_rx) = self.body_rx.as_mut() else {
            self.eof = true;
            return Ok(None);
        };
        while let Some(ev) = body_rx.recv().await {
            match ev? {
                BodyEvent::Data(_) => {}
                BodyEvent::Trailers(tr) => {
                    self.eof = true;
                    return Ok(Some(tr));
                }
            }
        }
        self.eof = true;
        Ok(None)
    }

    #[inline]
    pub fn is_end_stream(&self) -> bool {
        self.eof && self.inline_body.is_none()
    }
}

#[derive(Debug)]
pub struct Http2ClientSendStream {
    stream_id: u32,
    cmd_tx: mpsc::UnboundedSender<ClientCmd>,
    queued_send_bytes: Option<Arc<AtomicUsize>>,
    send_notify: Option<Arc<Notify>>,
    max_send_buffer_size: usize,
    finished: bool,
}

impl Http2ClientSendStream {
    #[inline]
    pub fn send_data(&mut self, data: Bytes, end_stream: bool) -> Result<(), Http2Outcome> {
        if self.finished {
            return Ok(());
        }
        self.finished = end_stream;
        if let Some(ref q) = self.queued_send_bytes {
            q.fetch_add(data.len(), Ordering::Release);
        }
        self.cmd_tx
            .send(ClientCmd::SendData {
                stream_id: self.stream_id,
                data,
                end_stream,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    pub async fn send_chunk(&mut self, data: Bytes, end_stream: bool) -> Result<(), Http2Outcome> {
        if self.finished {
            return Ok(());
        }
        if let (Some(q), Some(notify)) = (&self.queued_send_bytes, &self.send_notify) {
            while q.load(Ordering::Acquire) >= self.max_send_buffer_size {
                if self.cmd_tx.is_closed() {
                    return Err(Http2Outcome::ConnectionClosed);
                }
                notify.notified().await;
            }
        }
        self.send_data(data, end_stream)
    }

    #[inline]
    pub fn send_trailers(&mut self, trailers: HeaderWorkspace) -> Result<(), Http2Outcome> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.cmd_tx
            .send(ClientCmd::SendTrailers {
                stream_id: self.stream_id,
                trailers,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    #[inline]
    pub fn send_reset(&mut self, code: H2ErrorCode) {
        self.finished = true;
        let _ = self.cmd_tx.send(ClientCmd::ResetStream {
            stream_id: self.stream_id,
            code,
        });
    }
}

async fn run_client_driver<IO>(
    mut conn: H2Connection,
    mut rd: tokio::io::ReadHalf<IO>,
    mut wr: tokio::io::WriteHalf<IO>,
    mut cmd_rx: mpsc::UnboundedReceiver<ClientCmd>,
    cmd_tx: mpsc::UnboundedSender<ClientCmd>,
    healthy: Arc<AtomicBool>,
) where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut streams: HashMap<u32, ActiveClientStream> = HashMap::new();
    let mut read_buf = vec![0u8; 32 * 1024];
    let mut write_buf = BytesMut::with_capacity(16 * 1024);
    let mut events: Vec<H2Event> = Vec::with_capacity(32);

    loop {
        conn.drain_outbound_into(&mut write_buf);

        if write_buf.is_empty() && conn.is_draining() && streams.is_empty() {
            break;
        }

        tokio::select! {
            biased;

            write_res = write_pending_buf(&mut wr, &mut write_buf), if !write_buf.is_empty() => {
                if write_res.is_err() {
                    break;
                }
            }

            read_res = rd.read(&mut read_buf) => {
                match read_res {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        match conn.feed_bytes_into(&read_buf[..n], &mut events) {
                            Ok(()) => {
                                dispatch_client_events(
                                    &mut events,
                                    &mut conn,
                                    &mut streams,
                                    &healthy,
                                );
                            }
                            Err(proto_err) => {
                                healthy.store(false, Ordering::Release);
                                conn.drain_outbound_into(&mut write_buf);
                                if !write_buf.is_empty() {
                                    let _ = wr.write_all(&write_buf).await;
                                }
                                fail_all_client_streams(
                                    &mut streams,
                                    Http2Outcome::Protocol(proto_err),
                                );
                                cmd_rx.close();
                                drain_failed_client_cmds(&mut cmd_rx);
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
                handle_client_cmd(first, &mut conn, &mut streams, &cmd_tx);
                for _ in 0..64 {
                    match cmd_rx.try_recv() {
                        Ok(cmd) => handle_client_cmd(cmd, &mut conn, &mut streams, &cmd_tx),
                        Err(_) => break,
                    }
                }
            }
        }
    }

    healthy.store(false, Ordering::Release);
    if !write_buf.is_empty() {
        let _ = wr.write_all(&write_buf).await;
        let _ = wr.flush().await;
    }
    fail_all_client_streams(&mut streams, Http2Outcome::ConnectionClosed);
    cmd_rx.close();
    drain_failed_client_cmds(&mut cmd_rx);
}

fn drain_failed_client_cmds(cmd_rx: &mut mpsc::UnboundedReceiver<ClientCmd>) {
    while let Ok(cmd) = cmd_rx.try_recv() {
        match cmd {
            ClientCmd::SendRequest {
                uri,
                headers,
                sid_tx,
                ..
            } => {
                let _ = sid_tx.send(Err((Http2Outcome::ConnectionClosed, uri, headers)));
            }
            ClientCmd::SendBufferedRequest {
                uri,
                headers,
                resp_tx,
                ..
            } => {
                let _ = resp_tx.send(Err((Http2Outcome::ConnectionClosed, uri, headers)));
            }
            _ => {}
        }
    }
}

fn handle_client_cmd(
    cmd: ClientCmd,
    conn: &mut H2Connection,
    streams: &mut HashMap<u32, ActiveClientStream>,
    cmd_tx: &mpsc::UnboundedSender<ClientCmd>,
) {
    match cmd {
        ClientCmd::SendRequest {
            method,
            uri,
            headers,
            end_stream,
            sid_tx,
            queued_send_bytes,
            send_notify,
            stream_max_body,
        } => {
            let res = conn.send_request(&method, &uri, &headers, end_stream);
            match res {
                Ok(stream_id) => {
                    let (head_tx, head_rx) = oneshot::channel();
                    streams.insert(
                        stream_id,
                        ActiveClientStream {
                            head_tx: Some(ClientResponseTx::Streaming(head_tx)),
                            body_tx: None,
                            cmd_tx: cmd_tx.clone(),
                            queued_send_bytes,
                            send_notify,
                            max_body_size: stream_max_body,
                        },
                    );
                    let _ = sid_tx.send(Ok((stream_id, head_rx, uri, headers)));
                }
                Err(pe) => {
                    let err = map_send_request_err(conn, pe);
                    let _ = sid_tx.send(Err((err, uri, headers)));
                }
            }
        }
        ClientCmd::SendBufferedRequest {
            method,
            uri,
            headers,
            body,
            resp_tx,
            stream_max_body,
        } => {
            let has_body = body.as_ref().is_some_and(|b| !b.is_empty());
            match conn.send_request(&method, &uri, &headers, !has_body) {
                Ok(stream_id) => {
                    if let Some(payload) = body
                        && !payload.is_empty()
                    {
                        let _ = conn.send_data(stream_id, payload, true);
                    }
                    streams.insert(
                        stream_id,
                        ActiveClientStream {
                            head_tx: Some(ClientResponseTx::Buffered {
                                tx: resp_tx,
                                uri,
                                headers,
                            }),
                            body_tx: None,
                            cmd_tx: cmd_tx.clone(),
                            queued_send_bytes: None,
                            send_notify: None,
                            max_body_size: stream_max_body,
                        },
                    );
                }
                Err(pe) => {
                    let err = map_send_request_err(conn, pe);
                    let _ = resp_tx.send(Err((err, uri, headers)));
                }
            }
        }
        ClientCmd::SendData {
            stream_id,
            data,
            end_stream,
        } => {
            let len = data.len();
            let _ = conn.send_data(stream_id, data, end_stream);
            if let Some(st) = streams.get(&stream_id) {
                if let Some(ref q) = st.queued_send_bytes {
                    q.fetch_sub(len, Ordering::AcqRel);
                }
                if let Some(ref n) = st.send_notify {
                    n.notify_one();
                }
            }
        }
        ClientCmd::SendTrailers {
            stream_id,
            trailers,
        } => {
            let _ = conn.send_trailers(stream_id, &trailers);
        }
        ClientCmd::ReleaseRecvCapacity { stream_id, bytes } => {
            conn.release_recv_capacity(stream_id, bytes);
        }
        ClientCmd::ResetStream { stream_id, code } => {
            conn.send_reset(stream_id, code);
            if let Some(st) = streams.remove(&stream_id)
                && let Some(n) = st.send_notify
            {
                n.notify_waiters();
            }
        }
    }
}

#[inline]
fn map_send_request_err(conn: &H2Connection, pe: crate::proto::H2ProtocolError) -> Http2Outcome {
    if pe.code == H2ErrorCode::REFUSED_STREAM {
        if let Some(last) = conn.peer_goaway_last_stream_id() {
            Http2Outcome::GoAway {
                last_stream_id: last,
                code: H2ErrorCode::NO_ERROR,
            }
        } else {
            Http2Outcome::StreamReset(H2ErrorCode::REFUSED_STREAM)
        }
    } else {
        Http2Outcome::Protocol(pe)
    }
}

fn dispatch_client_events(
    events: &mut Vec<H2Event>,
    conn: &mut H2Connection,
    streams: &mut HashMap<u32, ActiveClientStream>,
    healthy: &Arc<AtomicBool>,
) {
    let mut iter = events.drain(..).peekable();
    while let Some(ev) = iter.next() {
        match ev {
            H2Event::ResponseHeaders {
                stream_id,
                decoded,
                end_stream,
            } => {
                if let Some(st) = streams.get_mut(&stream_id) {
                    let status = decoded.status.unwrap_or(StatusCode::OK);
                    if status.is_informational() && !end_stream {
                        continue;
                    }
                    if let Some(head_tx) = st.head_tx.take() {
                        let (body_rx, inline_body, eof, bytes_received, remove_now) = if end_stream
                        {
                            (None, None, true, 0, true)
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
                                let inline = (!payload.is_empty()).then_some(payload);
                                (None, inline, true, plen, true)
                            } else {
                                (None, None, true, 0, true)
                            }
                        } else {
                            let (body_tx, body_rx) = mpsc::unbounded_channel();
                            st.body_tx = Some(body_tx);
                            (Some(body_rx), None, false, 0, false)
                        };

                        let resp = Http2ClientResponse {
                            status,
                            headers: decoded.headers,
                            body: Http2ClientRecvStream {
                                stream_id,
                                body_rx,
                                inline_body,
                                cmd_tx: st.cmd_tx.clone(),
                                trailers: None,
                                eof,
                                max_body_size: st.max_body_size,
                                bytes_received,
                            },
                        };
                        head_tx.send_ok(resp);
                        if remove_now {
                            streams.remove(&stream_id);
                        }
                    } else if end_stream {
                        streams.remove(&stream_id);
                    }
                }
            }
            H2Event::Data {
                stream_id,
                payload,
                end_stream,
            } => {
                if let Some(st) = streams.get(&stream_id) {
                    if !payload.is_empty()
                        && let Some(ref body_tx) = st.body_tx
                    {
                        let _ = body_tx.send(Ok(BodyEvent::Data(payload)));
                    }
                    if end_stream {
                        streams.remove(&stream_id);
                    }
                }
            }
            H2Event::Trailers {
                stream_id,
                trailers,
            } => {
                if let Some(st) = streams.remove(&stream_id)
                    && let Some(ref body_tx) = st.body_tx
                {
                    let _ = body_tx.send(Ok(BodyEvent::Trailers(trailers)));
                }
            }
            H2Event::StreamReset {
                stream_id,
                error_code,
            } => {
                if let Some(mut st) = streams.remove(&stream_id) {
                    if let Some(ref n) = st.send_notify {
                        n.notify_waiters();
                    }
                    if let Some(head_tx) = st.head_tx.take() {
                        head_tx.send_err(Http2Outcome::StreamReset(error_code));
                    } else if let Some(ref body_tx) = st.body_tx {
                        let _ = body_tx.send(Err(Http2Outcome::StreamReset(error_code)));
                    }
                }
            }
            H2Event::GoAway {
                last_stream_id,
                error_code,
            } => {
                healthy.store(false, Ordering::Release);
                let refused: Vec<u32> = streams
                    .keys()
                    .copied()
                    .filter(|&sid| sid > last_stream_id)
                    .collect();
                for sid in refused {
                    if let Some(mut st) = streams.remove(&sid) {
                        let err = Http2Outcome::GoAway {
                            last_stream_id,
                            code: error_code,
                        };
                        if let Some(ref n) = st.send_notify {
                            n.notify_waiters();
                        }
                        if let Some(head_tx) = st.head_tx.take() {
                            head_tx.send_err(err);
                        } else if let Some(ref body_tx) = st.body_tx {
                            let _ = body_tx.send(Err(err));
                        }
                    }
                }
            }
            H2Event::RequestHeaders { .. } => {}
        }
    }
}

fn fail_all_client_streams(streams: &mut HashMap<u32, ActiveClientStream>, err: Http2Outcome) {
    let msg = err.to_string();
    for (_sid, mut st) in streams.drain() {
        let cloned = match &err {
            Http2Outcome::GoAway {
                last_stream_id,
                code,
            } => Http2Outcome::GoAway {
                last_stream_id: *last_stream_id,
                code: *code,
            },
            Http2Outcome::StreamReset(c) => Http2Outcome::StreamReset(*c),
            Http2Outcome::Protocol(p) => Http2Outcome::Protocol(p.clone()),
            _ => Http2Outcome::Parse(msg.clone()),
        };
        if let Some(ref n) = st.send_notify {
            n.notify_waiters();
        }
        if let Some(head_tx) = st.head_tx.take() {
            head_tx.send_err(cloned);
        } else if let Some(ref body_tx) = st.body_tx {
            let _ = body_tx.send(Err(cloned));
        }
    }
}
