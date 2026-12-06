use bytes::{Bytes, BytesMut};
use http::header::CONTENT_TYPE;
use http::{HeaderValue, StatusCode};
use velda_core::{Body, HeaderWorkspace};
use velda_http2::server::response::{Http2Responder, Http2StreamSender};

use crate::GrpcStatus;
use crate::frame::encode_grpc_frame;
use crate::outcome::GrpcOutcome;
use crate::wire::{GrpcWire, X_REQUEST_ID};

#[derive(Debug, Clone)]
pub struct GrpcServerResponseHead {
    pub status: StatusCode,
    pub grpc_status: GrpcStatus,
    pub headers: HeaderWorkspace,
    pub trailers: HeaderWorkspace,
}

impl GrpcServerResponseHead {
    #[inline]
    pub fn new(
        grpc_status: GrpcStatus,
        headers: HeaderWorkspace,
        trailers: HeaderWorkspace,
    ) -> Self {
        Self {
            status: StatusCode::OK,
            grpc_status,
            headers,
            trailers,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GrpcServerResponse {
    pub head: GrpcServerResponseHead,
    pub body: Body,
}

impl GrpcServerResponse {
    #[inline]
    pub fn new(
        grpc_status: GrpcStatus,
        headers: HeaderWorkspace,
        trailers: HeaderWorkspace,
        body: Body,
    ) -> Self {
        Self {
            head: GrpcServerResponseHead::new(grpc_status, headers, trailers),
            body,
        }
    }

    pub fn unary(
        status: GrpcStatus,
        payload: Option<Bytes>,
        extra_headers: Option<HeaderWorkspace>,
    ) -> Self {
        let headers = extra_headers.unwrap_or_else(|| HeaderWorkspace::empty(4));
        let trailers = status.to_trailer_workspace(None);
        let body = match payload {
            Some(b) => Body::Bytes(b),
            None => Body::Empty,
        };
        Self::new(status, headers, trailers, body)
    }

    pub fn trailers_only(status: GrpcStatus, message: Option<&str>) -> Self {
        let trailers = status.to_trailer_workspace(message);
        Self::new(status, HeaderWorkspace::empty(0), trailers, Body::Empty)
    }

    pub fn into_l7_response(self) -> velda_core::L7Response {
        let mut headers = self.head.headers;
        for (name, val) in self.head.trailers.iter() {
            headers.append(name, val.clone());
        }
        velda_core::L7Response::new(self.head.status, http::Version::HTTP_2, headers, self.body)
    }
}

#[derive(Debug)]
pub struct GrpcResponder {
    pub inner: Http2Responder,
}

impl GrpcResponder {
    #[inline]
    pub fn new(inner: Http2Responder) -> Self {
        Self { inner }
    }

    #[inline]
    pub fn with_request_id(mut self, request_id: Option<HeaderValue>) -> Self {
        self.inner.request_id = request_id;
        self
    }

    pub async fn send_unary_response(
        &mut self,
        status: GrpcStatus,
        payload: Option<&[u8]>,
        extra_headers: Option<HeaderWorkspace>,
    ) -> Result<(), GrpcOutcome> {
        let mut headers = extra_headers.unwrap_or_else(|| HeaderWorkspace::empty(4));
        headers.insert(CONTENT_TYPE, GrpcWire::CONTENT_TYPE_VALUE);
        if let Some(ref req_id) = self.inner.request_id {
            headers.insert_bypass(X_REQUEST_ID, req_id.clone());
        }

        let is_trailers_only = payload.is_none() && status != GrpcStatus::Ok;
        if is_trailers_only {
            headers.insert(GrpcWire::STATUS_NAME, status.code_header_value());
            self.inner
                .send_parts(StatusCode::OK, &headers, &Body::Empty)
                .map_err(GrpcOutcome::from_http2)?;
            return Ok(());
        }

        let mut sender = self
            .inner
            .send_stream_response(StatusCode::OK, &headers)
            .map_err(GrpcOutcome::from_http2)?;

        if let Some(data) = payload {
            let mut buf = BytesMut::new();
            encode_grpc_frame(data, false, &mut buf);
            sender
                .send_chunk(buf.freeze())
                .await
                .map_err(GrpcOutcome::from_http2)?;
        }

        sender
            .send_trailers(status.to_trailer_workspace(None))
            .map_err(GrpcOutcome::from_http2)?;
        Ok(())
    }

    #[cold]
    pub fn send_trailers_only(
        &mut self,
        status: GrpcStatus,
        message: Option<&str>,
    ) -> Result<(), GrpcOutcome> {
        let mut headers = HeaderWorkspace::empty(4);
        headers.insert(CONTENT_TYPE, GrpcWire::CONTENT_TYPE_VALUE);
        if let Some(ref req_id) = self.inner.request_id {
            headers.insert_bypass(X_REQUEST_ID, req_id.clone());
        }
        headers.insert(GrpcWire::STATUS_NAME, status.code_header_value());
        if let Some(val) = message.and_then(|m| HeaderValue::from_str(m).ok()) {
            headers.insert(GrpcWire::MESSAGE_NAME, val);
        }

        self.inner
            .send_parts(StatusCode::OK, &headers, &Body::Empty)
            .map_err(GrpcOutcome::from_http2)?;
        Ok(())
    }

    pub fn send_response_headers(
        &mut self,
        status: StatusCode,
        headers: &HeaderWorkspace,
        end_of_stream: bool,
    ) -> Result<Option<Http2StreamSender>, GrpcOutcome> {
        if end_of_stream {
            self.inner
                .send_parts(status, headers, &Body::Empty)
                .map_err(GrpcOutcome::from_http2)?;
            Ok(None)
        } else {
            let sender = self
                .inner
                .send_stream_response(status, headers)
                .map_err(GrpcOutcome::from_http2)?;
            Ok(Some(sender))
        }
    }
}
