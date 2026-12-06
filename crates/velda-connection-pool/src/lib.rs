mod config;
mod key;
mod lane;
mod lease;
mod multiplexed;
mod pool;
mod profile;
mod resource;
mod slab;

pub use config::{
    DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_LIFETIME, MAX_CONNS_PER_BUCKET, MAX_STREAMS_PER_CONN,
    PoolConfig, PoolStats, optimal_max_concurrent_streams, probed_max_idle_per_key,
};
pub use key::{
    ALPN_NONE, CompactPoolKey, PROTO_GRPC, PROTO_HTTP1, PROTO_HTTP2, PROTO_HTTP3, PROTO_TCP,
    SNI_NONE, TlsStringArena,
};
pub use lane::{CoreLane, CorePool, CoreTable, current_thread_lane, set_current_thread_lane};
pub use lease::{
    ConnectionLease, ExclusiveLease, ExclusiveReturnTarget, SequentialLease, StreamLease,
};
pub use multiplexed::{MAX_MUX_CONNS_PER_KEY, MultiplexedPool};
pub use pool::PoolManager;
pub use profile::{ConnectionProfile, ReuseMode};
pub use resource::PoolableResource;
