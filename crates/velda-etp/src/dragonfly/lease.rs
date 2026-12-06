use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::dragonfly::pool::DragonflyEtp;

define_arena_lease!(
    DragonflyLease,
    DragonflyEtp,
    EtpStream,
    connect_authenticated,
    |s| s.pool.config.id
);
