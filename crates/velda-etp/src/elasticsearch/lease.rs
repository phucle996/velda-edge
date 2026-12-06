use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::elasticsearch::pool::ElasticsearchEtp;

define_arena_lease!(
    ElasticsearchLease,
    ElasticsearchEtp,
    EtpStream,
    connect_fresh,
    |s| s.pool.config.id
);
