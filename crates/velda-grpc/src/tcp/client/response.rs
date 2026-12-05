use bytes::BytesMut;
use http::{StatusCode, Version};
use velda_core::{Body, HeaderWorkspace, L7Response};
use velda_http2::client::connection::{Http2ClientResponse, Http2ResponseFuture};

use crate::GrpcStatus;
use crate::outcome::GrpcOutcome;

#[derive(Debug, Clone)]
pub struct GrpcClientResponseHead {
    pub status: StatusCode,
    pub grpc_status: GrpcStatus,
    pub headers: HeaderWorkspace,
    pub trailers: HeaderWorkspace,
}

impl GrpcClientResponseHead {
    #[inline]
    pub fn new(
        status: StatusCode,
        grpc_status: GrpcStatus,
        headers: HeaderWorkspace,
        trailers: HeaderWorkspace,
    ) -> Self {
        Self {
            status,
            grpc_status,
            headers,
            trailers,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GrpcClientResponse {
    pub head: GrpcClientResponseHead,
    pub body: Body,
}

impl GrpcClientResponse {
    #[inline]
    pub fn new(head: GrpcClientResponseHead, body: Body) -> Self {
        Self { head, body }
    }

    pub fn from_l7(resp: &L7Response) -> Self {
        let grpc_status = resp
            .headers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u32>().ok())
            .map(GrpcStatus::from_code)
            .unwrap_or(GrpcStatus::Ok);

        let head = GrpcClientResponseHead::new(
            resp.status,
            grpc_status,
            resp.headers.clone(),
            HeaderWorkspace::empty(0),
        );

        Self {
            head,
            body: resp.body.clone(),
        }
    }

    pub fn into_l7(self) -> L7Response {
        let mut headers = self.head.headers;
        for (name, val) in self.head.trailers.iter() {
            headers.append(name, val.clone());
        }
        L7Response::new(self.head.status, Version::HTTP_2, headers, self.body)
    }

    pub fn into_server_response(self) -> crate::tcp::server::responder::GrpcServerResponse {
        crate::tcp::server::responder::GrpcServerResponse::new(
            self.head.grpc_status,
            self.head.headers,
            self.head.trailers,
            self.body,
        )
    }

    pub async fn decode_from_future(
        response_future: Http2ResponseFuture,
        max_body: usize,
    ) -> Result<Self, GrpcOutcome> {
        let Http2ClientResponse {
            status,
            headers,
            body: mut body_stream,
        } = response_future.await.map_err(GrpcOutcome::from_http2)?;

        let body = if body_stream.is_end_stream() {
            Body::Empty
        } else if let Some(chunk) = body_stream
            .recv_chunk()
            .await
            .map_err(GrpcOutcome::from_http2)?
        {
            let len = chunk.len();
            if len > max_body {
                return Err(GrpcOutcome::PayloadTooLarge(len));
            }

            if body_stream.is_end_stream() {
                Body::Bytes(chunk)
            } else {
                let mut resp_body = BytesMut::with_capacity(len * 2);
                resp_body.extend_from_slice(&chunk);

                while let Some(chunk) = body_stream
                    .recv_chunk()
                    .await
                    .map_err(GrpcOutcome::from_http2)?
                {
                    let len = chunk.len();
                    if resp_body.len() + len > max_body {
                        return Err(GrpcOutcome::PayloadTooLarge(resp_body.len() + len));
                    }
                    resp_body.extend_from_slice(&chunk);
                }

                Body::Bytes(resp_body.freeze())
            }
        } else {
            Body::Empty
        };

        let trailers = body_stream
            .trailers()
            .await
            .map_err(GrpcOutcome::from_http2)?
            .unwrap_or_else(|| HeaderWorkspace::empty(0));

        let grpc_status = trailers
            .get("grpc-status")
            .or_else(|| headers.get("grpc-status"))
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u32>().ok())
            .map(GrpcStatus::from_code)
            .unwrap_or(GrpcStatus::Ok);

        let head = GrpcClientResponseHead::new(status, grpc_status, headers, trailers);

        Ok(Self::new(head, body))
    }
}
