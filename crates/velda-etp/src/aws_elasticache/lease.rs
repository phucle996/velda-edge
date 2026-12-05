use crate::arena::define_arena_lease;
use crate::aws_elasticache::pool::AwsElastiCacheNodePool;
use crate::connect::EtpStream;

define_arena_lease!(
    AwsElastiCacheLease,
    AwsElastiCacheNodePool,
    EtpStream,
    connect_authenticated,
    |s| s.pool.id
);
