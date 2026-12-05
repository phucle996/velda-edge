mod cold;
mod config;
mod hot;
mod key;
mod lease;
mod multiplexed;
mod pool;
mod profile;
mod resource;
mod slab;
mod subpool;

pub use cold::ColdPool;
pub use config::{
    DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_LIFETIME, PoolConfig, PoolStats,
    optimal_max_concurrent_streams, probed_max_idle_per_key,
};
pub use hot::{HotLane, HotPool, HotTable, current_thread_lane, set_current_thread_lane};
pub use key::{
    ALPN_NONE, CompactPoolKey, PROTO_GRPC, PROTO_HTTP1, PROTO_HTTP2, PROTO_HTTP3, PROTO_TCP,
    SNI_NONE, TlsStringArena,
};
pub use lease::{
    ConnectionLease, ExclusiveLease, ExclusiveReturnTarget, SequentialLease, StreamLease,
};
pub use multiplexed::{MultiplexedConnection, MultiplexedPool};
pub use pool::PoolManager;
pub use profile::{ConnectionProfile, ReuseMode};
pub use resource::PoolableResource;
pub use subpool::SubPool;
