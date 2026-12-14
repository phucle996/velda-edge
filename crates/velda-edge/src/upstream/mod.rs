pub mod ai;
pub mod builder;
pub mod grpc;
pub mod http;
pub mod lb;
pub mod raw;
pub mod rdma;
pub mod table;

pub use ai::{AiLease, AiUpstream, AiUpstreamConfig};
pub use builder::{build_upstreams, build_upstreams_default};
pub use grpc::{GrpcTcpUpstream, GrpcUdpUpstream};
pub use http::{
    Http1Lease, Http1Upstream, Http2Upstream, Http3Upstream, LeaseGuard, UpstreamHttp1Stream,
};
pub use lb::{EdgeUpstream, LbAlgorithm};
pub use raw::{TcpUpstream, UdpUpstream};
pub use rdma::{RdmaClientResource, RdmaLease, RdmaUpstream};
pub use table::{GrpcUpstream, HttpUpstream, RawUpstream, SubUpstreamTable, UpstreamTable};
