use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use http::StatusCode;
use http::header::HeaderValue;
use tokio::sync::{Notify, mpsc};
use velda_core::memory::header::{HeaderWorkspace, X_REQUEST_ID};
use velda_core::{Body, L7Response};

use super::connection::ServerCmd;
use crate::headers::{sanitize_workspace_headers, sanitize_workspace_headers_owned};
use crate::outcome::Http2Outcome;
use crate::proto::frame::H2ErrorCode;

#[derive(Debug)]
pub struct Http2Responder {
    pub(crate) cmd_tx: mpsc::UnboundedSender<ServerCmd>,
    pub(crate) max_send_buffer_size: usize,
    pub stream_id: u32,
    pub request_id: Option<HeaderValue>,
    pub last_status: u16,
    pub last_bytes_tx: u64,
}

impl Http2Responder {
    #[inline]
    fn inject_metadata_headers(&self, headers: &mut HeaderWorkspace) {
        if let Some(ref req_id) = self.request_id {
            let mask = headers.proto_mask();
            if crate::headers::h2_is_indexed(mask)
                && (mask & crate::headers::H2_BIT_X_REQUEST_ID) == 0
            {
                headers.push_prehashed_bypass(
                    velda_core::memory::header::header_key(b"x-request-id"),
                    X_REQUEST_ID,
                    req_id.clone(),
                );
                headers.set_proto_mask_bits(crate::headers::H2_BIT_X_REQUEST_ID);
            } else {
                headers.insert_bypass(X_REQUEST_ID, req_id.clone());
            }
        }
    }

    pub fn send_response(&mut self, response: &L7Response) -> Result<(), Http2Outcome> {
        self.send_parts(response.status, &response.headers, &response.body)
    }

    #[inline]
    pub fn send_early_error(
        &mut self,
        status: StatusCode,
        alt_svc: Option<&HeaderValue>,
        cancel_upload: bool,
    ) -> Result<(), Http2Outcome> {
        self.last_status = status.as_u16();
        self.cmd_tx
            .send(ServerCmd::SendEarlyError {
                stream_id: self.stream_id,
                status,
                request_id: self.request_id.clone(),
                alt_svc: alt_svc.cloned(),
                cancel_upload,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    pub fn send_response_owned(&mut self, response: L7Response) -> Result<(), Http2Outcome> {
        self.last_status = response.status.as_u16();
        let is_no_body = response.status.is_informational()
            || response.status == StatusCode::NO_CONTENT
            || response.status == StatusCode::NOT_MODIFIED;
        let body_bytes = if is_no_body || response.body.is_empty() {
            Bytes::new()
        } else {
            self.last_bytes_tx += response.body.len() as u64;
            match response.body {
                Body::Bytes(b) => b,
                other => other.to_bytes(),
            }
        };

        let mut ws = sanitize_workspace_headers_owned(response.headers);
        self.inject_metadata_headers(&mut ws);

        self.cmd_tx
            .send(ServerCmd::SendResponse {
                stream_id: self.stream_id,
                status: response.status,
                headers: ws,
                body: body_bytes,
                end_stream: true,
                cancel_upload: false,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    pub fn send_response_and_cancel_upload(
        &mut self,
        response: &L7Response,
    ) -> Result<(), Http2Outcome> {
        self.send_internal(response.status, &response.headers, &response.body, true)
    }

    #[inline]
    pub fn send_reset(&mut self, code: H2ErrorCode) {
        let _ = self.cmd_tx.send(ServerCmd::ResetStream {
            stream_id: self.stream_id,
            code,
        });
    }

    pub fn send_parts(
        &mut self,
        status: StatusCode,
        headers: &HeaderWorkspace,
        body: &Body,
    ) -> Result<(), Http2Outcome> {
        self.send_internal(status, headers, body, false)
    }

    #[inline]
    fn send_internal(
        &mut self,
        status: StatusCode,
        headers: &HeaderWorkspace,
        body: &Body,
        cancel_upload: bool,
    ) -> Result<(), Http2Outcome> {
        self.last_status = status.as_u16();
        let is_no_body = status.is_informational()
            || status == StatusCode::NO_CONTENT
            || status == StatusCode::NOT_MODIFIED;
        let has_body = !is_no_body && !body.is_empty();
        let body_bytes = if has_body {
            self.last_bytes_tx += body.len() as u64;
            body.to_bytes()
        } else {
            Bytes::new()
        };

        let mut ws = sanitize_workspace_headers(headers);
        self.inject_metadata_headers(&mut ws);

        self.cmd_tx
            .send(ServerCmd::SendResponse {
                stream_id: self.stream_id,
                status,
                headers: ws,
                body: body_bytes,
                end_stream: true,
                cancel_upload,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    pub fn send_stream_response(
        &mut self,
        status: StatusCode,
        headers: &HeaderWorkspace,
    ) -> Result<Http2StreamSender, Http2Outcome> {
        self.last_status = status.as_u16();
        let mut ws = sanitize_workspace_headers(headers);
        self.inject_metadata_headers(&mut ws);

        let queued_send_bytes = Arc::new(AtomicUsize::new(0));
        let send_notify = Arc::new(Notify::new());
        let stream_closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.cmd_tx
            .send(ServerCmd::StartStreamResponse {
                stream_id: self.stream_id,
                status,
                headers: ws,
                queued_send_bytes: Arc::clone(&queued_send_bytes),
                send_notify: Arc::clone(&send_notify),
                stream_closed: Arc::clone(&stream_closed),
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)?;

        Ok(Http2StreamSender {
            stream_id: self.stream_id,
            cmd_tx: self.cmd_tx.clone(),
            queued_send_bytes,
            send_notify,
            stream_closed,
            max_send_buffer_size: self.max_send_buffer_size,
            bytes_sent: 0,
            finished: false,
        })
    }
}

#[derive(Debug)]
pub struct Http2StreamSender {
    stream_id: u32,
    cmd_tx: mpsc::UnboundedSender<ServerCmd>,
    queued_send_bytes: Arc<AtomicUsize>,
    send_notify: Arc<Notify>,
    stream_closed: Arc<std::sync::atomic::AtomicBool>,
    max_send_buffer_size: usize,
    pub bytes_sent: u64,
    finished: bool,
}

impl Http2StreamSender {
    #[inline]
    pub fn is_closed(&self) -> bool {
        self.stream_closed.load(Ordering::Acquire) || self.cmd_tx.is_closed()
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.send_notify.notified();
            if self.is_closed() {
                return;
            }
            notified.await;
        }
    }

    pub async fn send_chunk(&mut self, chunk: Bytes) -> Result<(), Http2Outcome> {
        if chunk.is_empty() || self.finished {
            return Ok(());
        }
        if self.is_closed() {
            return Err(Http2Outcome::ConnectionClosed);
        }
        while self.queued_send_bytes.load(Ordering::Acquire) >= self.max_send_buffer_size {
            if self.is_closed() {
                return Err(Http2Outcome::ConnectionClosed);
            }
            self.send_notify.notified().await;
        }
        if self.is_closed() {
            return Err(Http2Outcome::ConnectionClosed);
        }
        let len = chunk.len();
        self.queued_send_bytes.fetch_add(len, Ordering::Release);
        self.cmd_tx
            .send(ServerCmd::SendData {
                stream_id: self.stream_id,
                data: chunk,
                end_stream: false,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)?;
        self.bytes_sent += len as u64;
        Ok(())
    }

    pub fn send_trailers(&mut self, trailers: HeaderWorkspace) -> Result<(), Http2Outcome> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.cmd_tx
            .send(ServerCmd::SendTrailers {
                stream_id: self.stream_id,
                trailers: sanitize_workspace_headers(&trailers),
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    pub fn finish(&mut self) -> Result<(), Http2Outcome> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        self.cmd_tx
            .send(ServerCmd::SendData {
                stream_id: self.stream_id,
                data: Bytes::new(),
                end_stream: true,
            })
            .map_err(|_| Http2Outcome::ConnectionClosed)
    }

    #[inline]
    pub fn reset(&mut self, code: H2ErrorCode) {
        self.finished = true;
        let _ = self.cmd_tx.send(ServerCmd::ResetStream {
            stream_id: self.stream_id,
            code,
        });
    }
}
