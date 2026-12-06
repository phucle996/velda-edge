mod format;
mod sink;

use velda_observability::TelemetryBatch;

use crate::background::log_exporter::config::{LocalLogTargetConfig, TargetStream};
use crate::error::PluginError;

use self::format::format_std_log_payload;
use self::sink::StdLogSink;

pub(crate) struct LocalLogProvider {
    config: LocalLogTargetConfig,
    target: TargetStream,
    pub(super) flush_interval_ms: u64,
    sink: Option<StdLogSink>,
    out_buf: Vec<u8>,
}

impl LocalLogProvider {
    pub(super) fn new(config: LocalLogTargetConfig) -> Self {
        let target = TargetStream::parse(&config.target);
        let flush_interval_ms = config.flush_interval_ms.max(50);
        Self {
            config,
            target,
            flush_interval_ms,
            sink: None,
            out_buf: Vec::with_capacity(16384),
        }
    }

    pub(super) async fn prepare(&mut self) -> Result<(), PluginError> {
        self.sink = Some(StdLogSink::init(&self.target).await?);
        Ok(())
    }

    pub(super) async fn flush_batches(
        &mut self,
        batches: &[TelemetryBatch],
    ) -> Result<usize, PluginError> {
        let Some(sink) = self.sink.as_mut() else {
            return Err(PluginError::Config(
                "Local log provider invoked before prepare()".into(),
            ));
        };
        let record_count = format_std_log_payload(batches, &self.config.format, &mut self.out_buf);
        if record_count > 0 && !self.out_buf.is_empty() {
            sink.write_all(&self.out_buf).await?;
        }
        Ok(record_count)
    }
}
