use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub(crate) struct PipeOutcome {
    pub(crate) status_code: u16,
    pub(crate) bytes_rx: u64,
    pub(crate) bytes_tx: u64,
    pub(crate) upstream_addr: Option<(u128, u16)>,
    pub(crate) internal_status: velda_core::InternalStatus,
}

impl PipeOutcome {
    #[inline(always)]
    pub(crate) const fn http(
        status_code: u16,
        bytes_rx: u64,
        bytes_tx: u64,
        upstream_addr: Option<(u128, u16)>,
        internal_status: velda_core::InternalStatus,
    ) -> Self {
        Self {
            status_code,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            internal_status,
        }
    }

    #[inline(always)]
    pub(crate) const fn grpc(
        grpc_status: velda_grpc::GrpcStatus,
        bytes_rx: u64,
        bytes_tx: u64,
        upstream_addr: Option<(u128, u16)>,
        internal_status: velda_core::InternalStatus,
    ) -> Self {
        Self {
            status_code: grpc_status as u16,
            bytes_rx,
            bytes_tx,
            upstream_addr,
            internal_status,
        }
    }
}

#[inline(always)]
pub(crate) const fn internal_status_from_http(
    status: http::StatusCode,
) -> velda_core::InternalStatus {
    use http::StatusCode;
    use velda_core::InternalStatus;

    if status.as_u16() < 400 {
        return InternalStatus::Completed;
    }
    match status {
        StatusCode::BAD_REQUEST => InternalStatus::BadRequest,
        StatusCode::UNAUTHORIZED => InternalStatus::Unauthorized,
        StatusCode::FORBIDDEN => InternalStatus::Forbidden,
        StatusCode::NOT_FOUND => InternalStatus::RouteNotFound,
        StatusCode::METHOD_NOT_ALLOWED => InternalStatus::MethodNotAllowed,
        StatusCode::REQUEST_TIMEOUT => InternalStatus::RequestTimeout,
        StatusCode::CONFLICT => InternalStatus::Conflict,
        StatusCode::PAYLOAD_TOO_LARGE => InternalStatus::PayloadTooLarge,
        StatusCode::URI_TOO_LONG => InternalStatus::UriTooLong,
        StatusCode::UNSUPPORTED_MEDIA_TYPE => InternalStatus::UnsupportedMediaType,
        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE => InternalStatus::HeaderFieldsTooLarge,
        StatusCode::TOO_MANY_REQUESTS => InternalStatus::RateLimited,
        StatusCode::BAD_GATEWAY => InternalStatus::UpstreamError,
        StatusCode::SERVICE_UNAVAILABLE => InternalStatus::ServiceUnavailable,
        StatusCode::GATEWAY_TIMEOUT => InternalStatus::UpstreamTimeout,
        _ if status.as_u16() < 500 => InternalStatus::BadRequest,
        _ => InternalStatus::InternalError,
    }
}

#[inline(always)]
pub(crate) const fn internal_status_from_grpc(
    status: velda_grpc::GrpcStatus,
) -> velda_core::InternalStatus {
    use velda_core::InternalStatus;
    use velda_grpc::GrpcStatus;

    match status {
        GrpcStatus::Ok => InternalStatus::Completed,
        GrpcStatus::Cancelled => InternalStatus::ClientCanceled,
        GrpcStatus::InvalidArgument | GrpcStatus::OutOfRange => InternalStatus::BadRequest,
        GrpcStatus::DeadlineExceeded => InternalStatus::RequestTimeout,
        GrpcStatus::NotFound => InternalStatus::RouteNotFound,
        GrpcStatus::AlreadyExists | GrpcStatus::FailedPrecondition | GrpcStatus::Aborted => {
            InternalStatus::Conflict
        }
        GrpcStatus::PermissionDenied => InternalStatus::Forbidden,
        GrpcStatus::ResourceExhausted => InternalStatus::RateLimited,
        GrpcStatus::Unimplemented => InternalStatus::MethodNotAllowed,
        GrpcStatus::Unavailable => InternalStatus::ServiceUnavailable,
        GrpcStatus::Unauthenticated => InternalStatus::Unauthorized,
        GrpcStatus::Unknown | GrpcStatus::Internal | GrpcStatus::DataLoss => {
            InternalStatus::InternalError
        }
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
