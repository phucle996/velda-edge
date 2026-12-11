use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub(crate) struct PipeOutcome {
    pub(crate) status_code: u16,
    pub(crate) bytes_rx: u64,
    pub(crate) bytes_tx: u64,
    pub(crate) upstream_addr: Option<(u128, u16)>,
    pub(crate) reason: velda_core::Reason,
}

impl PipeOutcome {
    #[inline(always)]
    pub(crate) const fn http(
        status_code: u16,
        bytes_rx: u64,
        bytes_tx: u64,
        upstream_addr: Option<(u128, u16)>,
        reason: velda_core::Reason,
    ) -> Self {
        Self {
            status_code,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            reason,
        }
    }

    #[inline(always)]
    pub(crate) const fn grpc(
        grpc_status: velda_grpc::GrpcStatus,
        bytes_rx: u64,
        bytes_tx: u64,
        upstream_addr: Option<(u128, u16)>,
        reason: velda_core::Reason,
    ) -> Self {
        Self {
            status_code: grpc_status as u16,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            reason,
        }
    }
}

#[inline(always)]
pub(crate) const fn reason_from_http(status: http::StatusCode) -> velda_core::Reason {
    use http::StatusCode;
    use velda_core::Reason;

    if status.as_u16() < 400 {
        return Reason::Ok;
    }
    match status {
        StatusCode::BAD_REQUEST => Reason::BadRequest,
        StatusCode::UNAUTHORIZED => Reason::Unauthorized,
        StatusCode::FORBIDDEN => Reason::Forbidden,
        StatusCode::NOT_FOUND => Reason::RouteNotFound,
        StatusCode::METHOD_NOT_ALLOWED => Reason::MethodNotAllowed,
        StatusCode::REQUEST_TIMEOUT => Reason::RequestTimeout,
        StatusCode::CONFLICT => Reason::Conflict,
        StatusCode::PAYLOAD_TOO_LARGE => Reason::PayloadTooLarge,
        StatusCode::URI_TOO_LONG => Reason::UriTooLong,
        StatusCode::UNSUPPORTED_MEDIA_TYPE => Reason::UnsupportedMediaType,
        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE => Reason::HeaderFieldsTooLarge,
        StatusCode::TOO_MANY_REQUESTS => Reason::RateLimited,
        StatusCode::BAD_GATEWAY => Reason::UpstreamError,
        StatusCode::SERVICE_UNAVAILABLE => Reason::ServiceUnavailable,
        StatusCode::GATEWAY_TIMEOUT => Reason::UpstreamTimeout,
        _ if status.as_u16() < 500 => Reason::BadRequest,
        _ => Reason::InternalError,
    }
}

#[inline(always)]
pub(crate) const fn reason_from_grpc(status: velda_grpc::GrpcStatus) -> velda_core::Reason {
    use velda_core::Reason;
    use velda_grpc::GrpcStatus;

    match status {
        GrpcStatus::Ok => Reason::Ok,
        GrpcStatus::Cancelled => Reason::ClientCanceled,
        GrpcStatus::InvalidArgument | GrpcStatus::OutOfRange => Reason::BadRequest,
        GrpcStatus::DeadlineExceeded => Reason::RequestTimeout,
        GrpcStatus::NotFound => Reason::RouteNotFound,
        GrpcStatus::AlreadyExists | GrpcStatus::FailedPrecondition | GrpcStatus::Aborted => {
            Reason::Conflict
        }
        GrpcStatus::PermissionDenied => Reason::Forbidden,
        GrpcStatus::ResourceExhausted => Reason::RateLimited,
        GrpcStatus::Unimplemented => Reason::MethodNotAllowed,
        GrpcStatus::Unavailable => Reason::ServiceUnavailable,
        GrpcStatus::Unauthenticated => Reason::Unauthorized,
        GrpcStatus::Unknown | GrpcStatus::Internal | GrpcStatus::DataLoss => Reason::InternalError,
    }
}

pub(crate) struct ConnMetricGuard;

impl ConnMetricGuard {
    #[inline(always)]
    pub(crate) fn enter() -> Self {
        velda_observability::global_metrics()
            .global()
            .connection_opened();
        Self
    }
}

impl Drop for ConnMetricGuard {
    #[inline(always)]
    fn drop(&mut self) {
        velda_observability::global_metrics()
            .global()
            .connection_closed();
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DownstreamMeta {
    pub(crate) listener_id: Arc<str>,
    pub(crate) peer_ip: u128,
    pub(crate) peer_port_be: u16,
    pub(crate) local_ip: u128,
    pub(crate) local_port_be: u16,
    pub(crate) is_tls: bool,
    pub(crate) ja4: u64,
    pub(crate) tls_traits: u16,
    pub(crate) client_ip_header: http::HeaderValue,
    pub(crate) listener_port_header: http::HeaderValue,
    pub(crate) alt_svc_header: Option<http::HeaderValue>,
    pub(crate) memory_arena: Arc<velda_core::memory::MemoryArena>,
    pub(crate) io_owner: velda_core::memory::OwnerId,
}

impl DownstreamMeta {
    pub(crate) fn new(
        listener_id: Arc<str>,
        peer: SocketAddr,
        local_addr: SocketAddr,
        is_tls: bool,
        alt_svc_header: Option<http::HeaderValue>,
        memory_arena: &Arc<velda_core::memory::MemoryArena>,
        io_owner: velda_core::memory::OwnerId,
    ) -> Self {
        let (peer_ip, peer_port_be) = velda_sock::socket_addr_to_raw(peer);
        let (local_ip, local_port_be) = velda_sock::socket_addr_to_raw(local_addr);
        let (ip_buf, ip_len) = velda_core::lut::ip::format_ip_bytes(peer_ip);
        let client_ip_header = http::HeaderValue::from_bytes(&ip_buf[..ip_len])
            .unwrap_or_else(|_| http::HeaderValue::from_static("127.0.0.1"));
        let listener_port_header = http::HeaderValue::from(local_addr.port());
        Self {
            listener_id,
            peer_ip,
            peer_port_be,
            local_ip,
            local_port_be,
            is_tls,
            ja4: 0,
            tls_traits: 0,
            client_ip_header,
            listener_port_header,
            alt_svc_header,
            memory_arena: Arc::clone(memory_arena),
            io_owner,
        }
    }

    #[inline(always)]
    pub(crate) fn with_tls_signals(mut self, ja4: u64, tls_traits: u16) -> Self {
        self.ja4 = ja4;
        self.tls_traits = tls_traits;
        self
    }

    #[inline]
    pub(crate) fn inject_response_headers(&self, headers: &mut velda_core::HeaderWorkspace) {
        if let Some(ref alt_svc) = self.alt_svc_header
            && !headers.contains_key(&http::header::ALT_SVC)
        {
            headers.insert_bypass(http::header::ALT_SVC, alt_svc.clone());
        }
    }
}
