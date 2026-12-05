use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::s3::pool::S3Etp;

define_arena_lease!(S3Lease, S3Etp, EtpStream, connect_fresh, |s| s
    .pool
    .config
    .id);
