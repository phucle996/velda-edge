use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::postgres::pool::PostgresEtp;

define_arena_lease!(
    PostgresLease,
    PostgresEtp,
    EtpStream,
    connect_authenticated,
    |s| s.pool.config.id
);
