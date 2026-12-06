use std::time::Duration;

use velda_etp::aws_elasticache::AwsElastiCacheEtp;

use super::super::cache::ColdOutcome;
use super::resp_kv::{RespBackendRef, lookup_resp};

pub(super) async fn lookup(
    etp: &AwsElastiCacheEtp,
    key_prefix: &str,
    key_hex: &[u8; 64],
    timeout: Duration,
) -> (Option<u64>, ColdOutcome) {
    lookup_resp(
        RespBackendRef::AwsElastiCache(etp),
        key_prefix,
        key_hex,
        timeout,
    )
    .await
}
