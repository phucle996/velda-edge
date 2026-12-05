use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::redis::standalone::pool::RedisStandalonePool;

define_arena_lease!(
    RedisLease,
    RedisStandalonePool,
    EtpStream,
    connect_authenticated,
    |s| s.pool.id
);
