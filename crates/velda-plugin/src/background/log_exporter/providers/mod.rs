pub(super) mod clickhouse;
mod elasticsearch;
mod kafka;
mod local;
mod loki;
mod otlp;
mod s3;

use std::sync::Arc;

use velda_etp::clickhouse::ClickHouseEtp;
use velda_etp::elasticsearch::ElasticsearchEtp;
use velda_etp::kafka::KafkaEtp;
use velda_etp::loki::LokiEtp;
use velda_etp::otlp::OtlpEtp;
use velda_etp::s3::S3Etp;
use velda_etp::{EtpBackend, EtpInstance};
use velda_observability::{TelemetryBatch, TelemetryRecord};

#[inline(always)]
pub(super) fn prefetch_telemetry_ahead(recs: &[TelemetryRecord], idx: usize) {
    if idx + 4 >= recs.len() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: idx + 4 < recs.len() guarantees a valid 256-byte TelemetryRecord; _mm_prefetch is hint-only.
    unsafe {
        use core::arch::x86_64::*;
        let next_rec = recs.get_unchecked(idx + 4) as *const TelemetryRecord as *const i8;
        _mm_prefetch(next_rec, _MM_HINT_T1);
        _mm_prefetch(next_rec.add(64), _MM_HINT_T1);
        _mm_prefetch(next_rec.add(128), _MM_HINT_T1);
        _mm_prefetch(next_rec.add(192), _MM_HINT_T1);
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: idx + 4 < recs.len() guarantees a valid 256-byte TelemetryRecord; prfm is a non-faulting hint.
    unsafe {
        let base = recs.get_unchecked(idx + 4) as *const TelemetryRecord as *const u8;
        core::arch::asm!(
            "prfm pldl2keep, [{p}]",
            "prfm pldl2keep, [{p}, #64]",
            "prfm pldl2keep, [{p}, #128]",
            "prfm pldl2keep, [{p}, #192]",
            p = in(reg) base,
            options(nostack, preserves_flags, readonly),
        );
    }
}

use crate::error::PluginError;

use super::config::{
    ClickHouseTargetConfig, ElasticsearchTargetConfig, EtpLogTargetConfig, KafkaTargetConfig,
    LocalLogTargetConfig, LokiTargetConfig, OtlpLogTargetConfig, S3TargetConfig,
};

use self::clickhouse::ClickHouseLogProvider;
use self::elasticsearch::ElasticsearchLogProvider;
use self::kafka::KafkaLogProvider;
use self::local::LocalLogProvider;
use self::loki::LokiLogProvider;
use self::otlp::OtlpLogProvider;
use self::s3::S3LogProvider;

#[derive(Clone)]
pub(super) enum EtpLogAttachment {
    ClickHouse {
        etp: Arc<ClickHouseEtp>,
        config: ClickHouseTargetConfig,
    },
    Elasticsearch {
        etp: Arc<ElasticsearchEtp>,
        config: ElasticsearchTargetConfig,
    },
    Loki {
        etp: Arc<LokiEtp>,
        config: LokiTargetConfig,
    },
    S3 {
        etp: Arc<S3Etp>,
        config: S3TargetConfig,
    },
    Kafka {
        etp: Arc<KafkaEtp>,
        config: KafkaTargetConfig,
    },
    Otlp {
        etp: Arc<OtlpEtp>,
        config: OtlpLogTargetConfig,
    },
}

impl EtpLogAttachment {
    pub(super) fn from_etp_instance(
        plugin_id: &str,
        cfg: &EtpLogTargetConfig,
        instance: &EtpInstance,
    ) -> Result<Self, PluginError> {
        match &instance.backend {
            EtpBackend::ClickHouse(pool) => Ok(Self::ClickHouse {
                etp: Arc::clone(pool),
                config: cfg.resolve_clickhouse()?,
            }),
            EtpBackend::Elasticsearch(pool) => Ok(Self::Elasticsearch {
                etp: Arc::clone(pool),
                config: cfg.resolve_elasticsearch()?,
            }),
            EtpBackend::Loki(pool) => Ok(Self::Loki {
                etp: Arc::clone(pool),
                config: cfg.resolve_loki()?,
            }),
            EtpBackend::S3(pool) => Ok(Self::S3 {
                etp: Arc::clone(pool),
                config: cfg.resolve_s3()?,
            }),
            EtpBackend::Kafka(pool) => Ok(Self::Kafka {
                etp: Arc::clone(pool),
                config: cfg.resolve_kafka()?,
            }),
            EtpBackend::Otlp(pool) => Ok(Self::Otlp {
                etp: Arc::clone(pool),
                config: cfg.resolve_otlp()?,
            }),
            _ => Err(PluginError::Config(format!(
                "Log plugin '{plugin_id}' requires a supported log ETP (clickhouse, elasticsearch, loki, s3, kafka, otlp) for etp_id '{}', got '{}'",
                cfg.etp_id, instance.kind
            ))),
        }
    }
}

pub(super) enum LogProvider {
    Local(LocalLogProvider),
    ClickHouse(ClickHouseLogProvider),
    Elasticsearch(ElasticsearchLogProvider),
    Loki(LokiLogProvider),
    S3(S3LogProvider),
    Kafka(KafkaLogProvider),
    Otlp(OtlpLogProvider),
}

impl LogProvider {
    pub(super) fn from_local(config: LocalLogTargetConfig) -> Self {
        Self::Local(LocalLogProvider::new(config))
    }

    pub(super) fn from_attachment(attachment: &EtpLogAttachment) -> Result<Self, PluginError> {
        match attachment {
            EtpLogAttachment::ClickHouse { etp, config } => Ok(Self::ClickHouse(
                ClickHouseLogProvider::new(Arc::clone(etp), config)?,
            )),
            EtpLogAttachment::Elasticsearch { etp, config } => Ok(Self::Elasticsearch(
                ElasticsearchLogProvider::new(Arc::clone(etp), config),
            )),
            EtpLogAttachment::Loki { etp, config } => {
                Ok(Self::Loki(LokiLogProvider::new(Arc::clone(etp), config)?))
            }
            EtpLogAttachment::S3 { etp, config } => {
                Ok(Self::S3(S3LogProvider::new(Arc::clone(etp), config)))
            }
            EtpLogAttachment::Kafka { etp, config } => {
                Ok(Self::Kafka(KafkaLogProvider::new(Arc::clone(etp), config)?))
            }
            EtpLogAttachment::Otlp { etp, config } => {
                Ok(Self::Otlp(OtlpLogProvider::new(Arc::clone(etp), config)?))
            }
        }
    }

    #[inline]
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Local(_) => "local",
            Self::ClickHouse(_) => "clickhouse",
            Self::Elasticsearch(_) => "elasticsearch",
            Self::Loki(_) => "loki",
            Self::S3(_) => "s3",
            Self::Kafka(_) => "kafka",
            Self::Otlp(_) => "otlp",
        }
    }

    #[inline]
    pub(super) fn flush_interval_ms(&self) -> u64 {
        match self {
            Self::Local(p) => p.flush_interval_ms,
            Self::ClickHouse(p) => p.flush_interval_ms,
            Self::Elasticsearch(p) => p.flush_interval_ms,
            Self::Loki(p) => p.flush_interval_ms,
            Self::S3(p) => p.flush_interval_ms,
            Self::Kafka(p) => p.flush_interval_ms,
            Self::Otlp(p) => p.flush_interval_ms,
        }
    }

    #[inline]
    pub(super) fn max_drain_batches(&self) -> usize {
        match self {
            Self::Elasticsearch(p) => p.max_drain_batches,
            Self::S3(p) => p.max_drain_batches,
            _ => 64,
        }
    }

    #[inline]
    pub(super) fn uses_exponential_backoff(&self) -> bool {
        matches!(self, Self::Otlp(_))
    }

    pub(super) async fn prepare(&mut self) -> Result<(), PluginError> {
        match self {
            Self::Local(p) => p.prepare().await,
            Self::ClickHouse(p) => p.prepare().await,
            Self::Kafka(p) => p.prepare().await,
            _ => Ok(()),
        }
    }

    pub(super) async fn flush_batches(
        &mut self,
        batches: &[TelemetryBatch],
    ) -> Result<usize, PluginError> {
        match self {
            Self::Local(p) => p.flush_batches(batches).await,
            Self::ClickHouse(p) => p.flush_batches(batches).await,
            Self::Elasticsearch(p) => p.flush_batches(batches).await,
            Self::Loki(p) => p.flush_batches(batches).await,
            Self::S3(p) => p.flush_batches(batches).await,
            Self::Kafka(p) => p.flush_batches(batches).await,
            Self::Otlp(p) => p.flush_batches(batches).await,
        }
    }
}
