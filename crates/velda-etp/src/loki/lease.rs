use crate::arena::define_arena_lease;
use crate::loki::pool::{LokiConn, LokiEtp};

define_arena_lease!(LokiLease, LokiEtp, LokiConn, connect_fresh, |s| s
    .pool
    .config
    .id);
