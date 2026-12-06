use std::sync::Arc;
use std::time::Duration;

use velda_etp::EtpError;
use velda_etp::aws_elasticache::AwsElastiCacheEtp;

use super::cluster::push_cluster;
use super::standalone::push_standalone;
use crate::pre_upstream::rate_limit::arena::{DirtyKeyDelta, ReconciledClusterTotal};

pub(super) async fn push_and_read_totals(
    etp: &Arc<AwsElastiCacheEtp>,
    key_prefix: &str,
    deltas: &[DirtyKeyDelta],
    io_timeout: Duration,
) -> Result<Vec<ReconciledClusterTotal>, EtpError> {
    if deltas.is_empty() {
        return Ok(Vec::new());
    }

    if !etp.is_cluster() {
        return push_standalone(etp, key_prefix, deltas, io_timeout).await;
    }

    push_cluster(etp, key_prefix, deltas, io_timeout).await
}
