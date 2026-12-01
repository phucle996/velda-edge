//! Layer 7 HTTP/3 to HTTP/3 Buffered Pipeline.
//!
//! Handles standard request-response RPCs forwarded natively over upstream HTTP/3 QUIC connection.
//!
//! In accordance with Velda Edge Hourglass Architecture:
//! Protocol crates (`velda-http3`) strictly provide primitives ("WHAT"),
//! while this edge pipeline module owns the end-to-end execution workflow ("HOW").

use std::sync::Arc;

use http::StatusCode;
use http::header::{CONTENT_TYPE, HeaderValue};
use velda_core::{Body, L7Request, L7Response};
use velda_http3::client::connector::Http3Client;
use velda_http3::config::Http3Config;
use velda_http3::outcome::Http3Outcome;

use crate::upstream::Http3Upstream;

/// Forward a buffered request over an active HTTP/3 client connection.
async fn forward_buffered(
    client: &Http3Client,
    req: &L7Request,
    config: &Http3Config,
) -> Result<L7Response, Http3Outcome> {
    let b = req.body.as_slice();
    if b.len() > config.max_body_size {
        return Err(Http3Outcome::PayloadTooLarge(b.len()));
    }

    let is_head = req.method == http::Method::HEAD;
    let resp = client.send_request(req.clone()).await?;

    if velda_http3::headers::h3_has_bit(
        resp.headers.proto_mask(),
        velda_http3::headers::H3_BIT_CONTENT_TYPE,
    ) && let Some(content_type) = resp
        .headers
        .get_prehashed(&velda_http3::headers::H3_KEY_CONTENT_TYPE)
        && content_type
            .as_bytes()
            .windows(b"text/event-stream".len())
            .any(|w| w.eq_ignore_ascii_case(b"text/event-stream"))
    {
        return Err(Http3Outcome::StreamingViolation(
            "Upstream returned text/event-stream (SSE), but server streaming is disabled on this listener".into(),
        ));
    }

    let b = resp.body.as_slice();
    if b.len() > config.max_body_size {
        return Err(Http3Outcome::PayloadTooLarge(b.len()));
    }

    let is_no_body = resp.status.is_informational()
        || resp.status == StatusCode::NO_CONTENT
        || resp.status == StatusCode::NOT_MODIFIED;

    if is_head || is_no_body {
        return Ok(L7Response::new(
            resp.status,
            resp.version,
            resp.headers,
            Body::Empty,
        ));
    }

    Ok(resp)
}

/// Serves a buffered HTTP/3 downstream request forwarded to an HTTP/3 upstream backend.
pub async fn serve(
    req: &L7Request,
    upstream: &Arc<Http3Upstream>,
) -> (L7Response, Option<(u128, u16)>, velda_core::InternalStatus) {
    let (client, lease) = match upstream.acquire(&upstream.config).await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "Failed to acquire upstream HTTP/3 connection"
            );
            return (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                None,
                velda_core::InternalStatus::UpstreamError,
            );
        }
    };
    let mut upstream_addr = Some(client.target());

    let mut pipe_res = forward_buffered(&client, req, &upstream.config).await;
    let mut _fresh_lease_guard = None;
    if pipe_res
        .as_ref()
        .err()
        .is_some_and(|e| e.is_connection_closed())
    {
        lease.mark_goaway();
        drop(lease);
        tracing::debug!(
            upstream = %upstream.id(),
            "HTTP/3 connection closed; self-healing with fresh QUIC connection"
        );
        if let Ok((fresh_client, fresh_lease)) = upstream.acquire_fresh(&upstream.config).await {
            upstream_addr = Some(fresh_client.target());
            pipe_res = forward_buffered(&fresh_client, req, &upstream.config).await;
            _fresh_lease_guard = Some(fresh_lease);
        }
    } else {
        drop(lease);
    }

    match pipe_res {
        Ok(resp) => (resp, upstream_addr, velda_core::InternalStatus::Completed),
        Err(e) => {
            tracing::warn!(
                error = %e,
                upstream = %upstream.id(),
                "HTTP/3 upstream buffered request failed"
            );
            (
                L7Response::from_bytes(
                    StatusCode::BAD_GATEWAY,
                    format!("502 Bad Gateway: {e}\n").into_bytes(),
                )
                .with_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8"),
                ),
                upstream_addr,
                velda_core::InternalStatus::UpstreamError,
            )
        }
    }
}
