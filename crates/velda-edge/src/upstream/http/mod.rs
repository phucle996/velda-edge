pub mod http1;
pub mod http2;
pub mod http3;

pub use http1::{Http1ClientResource, Http1Lease, Http1Upstream, LeaseGuard, UpstreamHttp1Stream};
pub use http2::{Http2ClientResource, Http2Upstream};
pub use http3::{Http3ClientResource, Http3Upstream};
