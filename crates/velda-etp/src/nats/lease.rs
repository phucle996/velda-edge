use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::nats::pool::NatsEtp;

define_arena_lease!(NatsLease, NatsEtp, EtpStream, connect_authenticated, |s| s
    .pool
    .config
    .id);
