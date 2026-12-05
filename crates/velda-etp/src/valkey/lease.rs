use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::valkey::pool::ValkeyNodePool;

define_arena_lease!(
    ValkeyLease,
    ValkeyNodePool,
    EtpStream,
    connect_authenticated,
    |s| s.pool.id
);
