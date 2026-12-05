use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::gcp_memorystore::pool::GcpMemorystoreNodePool;

define_arena_lease!(
    GcpMemorystoreLease,
    GcpMemorystoreNodePool,
    EtpStream,
    connect_authenticated,
    |s| s.pool.id
);
