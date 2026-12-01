//! AWS ElastiCache (Redis / Valkey) ETP Adapter for `api_key_auth`.
//!
//! ```text
//!   AwsElastiCacheEtp (Standalone | Cluster) ──► resp_kv::lookup_resp(GET <prefix>:<sha256_hex>)
//! ```

use std::time::Duration;

use velda_etp::aws_elasticache::AwsElastiCacheEtp;

use super::super::cache::ColdOutcome;
use super::resp_kv::{RespBackendRef, lookup_resp};

/// Fetches an API key JSON record from `AwsElastiCacheEtp` by 64-byte SHA-256 hex digest.
pub async fn lookup(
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
