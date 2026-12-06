use crate::arena::define_arena_lease;
use crate::otlp::pool::{OtlpConn, OtlpEtp};

define_arena_lease!(OtlpLease, OtlpEtp, OtlpConn, connect_fresh, |s| s
    .pool
    .config
    .id);
