mod format;
mod sigv4;
mod wire;

use std::sync::Arc;

use velda_etp::s3::S3Etp;
use velda_observability::TelemetryBatch;

use crate::background::log_exporter::config::S3TargetConfig;
use crate::error::PluginError;

use self::format::format_ndjson;
use self::wire::S3WireState;

pub(crate) struct S3LogProvider {
    pub(super) max_drain_batches: usize,
    pub(super) flush_interval_ms: u64,
    wire_state: S3WireState,
    payload_buf: Vec<u8>,
}

impl S3LogProvider {
    pub(super) fn new(etp: Arc<S3Etp>, cfg: &S3TargetConfig) -> Self {
        let wire_state = S3WireState::new(etp, cfg);
        Self {
            max_drain_batches: cfg.max_drain_batches.clamp(1, 4096),
            flush_interval_ms: cfg.flush_interval_ms.max(10),
            wire_state,
            payload_buf: Vec::with_capacity(256 * 1024),
        }
    }

    pub(super) async fn flush_batches(
        &mut self,
        batches: &[TelemetryBatch],
    ) -> Result<usize, PluginError> {
        self.payload_buf.clear();
        let encoded = format_ndjson(batches, &mut self.payload_buf);
        if encoded == 0 || self.payload_buf.is_empty() {
            return Ok(0);
        }

        let status = wire::upload_batch(&mut self.wire_state, &self.payload_buf).await?;
        if (200..300).contains(&status) {
            Ok(encoded)
        } else {
            Err(PluginError::Http(format!(
                "S3 PUT returned HTTP {status} for {encoded} records"
            )))
        }
    }
}
