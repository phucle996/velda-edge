use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::mysql::pool::MysqlEtp;

define_arena_lease!(
    MysqlLease,
    MysqlEtp,
    EtpStream,
    connect_authenticated,
    |s| s.pool.config.id
);
