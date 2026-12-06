use tokio::net::UdpSocket;

use crate::arena::define_arena_lease;
use crate::statsd::pool::StatsdEtp;

define_arena_lease!(StatsdLease, StatsdEtp, UdpSocket, connect_fresh, |s| s
    .pool
    .config
    .id);
