use crate::arena::define_arena_lease;
use crate::clickhouse::pool::ClickHouseEtp;
use crate::connect::EtpStream;

define_arena_lease!(
    ClickHouseLease,
    ClickHouseEtp,
    EtpStream,
    connect_fresh,
    |s| s.pool.config.id
);
