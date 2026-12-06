mod aws_elasticache;
mod dragonfly;
mod dynamodb;
mod gcp_memorystore;
mod mysql;
mod postgres;
mod redis;
mod upstash;
mod valkey;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::{Notify, watch};
use velda_etp::aws_elasticache::AwsElastiCacheEtp;
use velda_etp::dragonfly::DragonflyEtp;
use velda_etp::dynamodb::DynamoDbEtp;
use velda_etp::gcp_memorystore::GcpMemorystoreEtp;
use velda_etp::mysql::MysqlEtp;
use velda_etp::postgres::PostgresEtp;
use velda_etp::redis::RedisEtp;
use velda_etp::upstash::UpstashEtp;
use velda_etp::valkey::ValkeyEtp;
use velda_etp::{EtpBackend, EtpInstance};

use crate::error::PluginError;
use crate::post_response::openai_token_quota::local::SharedUsageArena;

#[derive(Debug, Clone)]
pub(crate) enum QuotaSyncProvider {
    Redis(Arc<RedisEtp>),
    Valkey(Arc<ValkeyEtp>),
    Dragonfly(Arc<DragonflyEtp>),
    AwsElastiCache(Arc<AwsElastiCacheEtp>),
    GcpMemorystore(Arc<GcpMemorystoreEtp>),
    Upstash(Arc<UpstashEtp>),
    Postgres(Arc<PostgresEtp>),
    MySql(Arc<MysqlEtp>),
    DynamoDb(Arc<DynamoDbEtp>),
}

pub(crate) struct QuotaSyncParams {
    pub(crate) plugin_id: String,
    pub(crate) arena: Arc<SharedUsageArena>,
    pub(crate) notify: Arc<Notify>,
    pub(crate) connected: Arc<AtomicBool>,
    pub(crate) provider: QuotaSyncProvider,
    pub(crate) micro_quota_batch: u64,
    pub(crate) batch_users: usize,
    pub(crate) sync_interval_ms: u64,
    pub(crate) task_weight: u32,
}

pub(crate) fn from_etp_instance(
    plugin_id: &str,
    etp_id: Option<&str>,
    instance: &EtpInstance,
) -> Result<QuotaSyncProvider, PluginError> {
    match &instance.backend {
        EtpBackend::Redis(pool) => Ok(QuotaSyncProvider::Redis(Arc::clone(pool))),
        EtpBackend::Valkey(pool) => Ok(QuotaSyncProvider::Valkey(Arc::clone(pool))),
        EtpBackend::Dragonfly(pool) => Ok(QuotaSyncProvider::Dragonfly(Arc::clone(pool))),
        EtpBackend::AwsElastiCache(pool) => Ok(QuotaSyncProvider::AwsElastiCache(Arc::clone(pool))),
        EtpBackend::GcpMemorystore(pool) => Ok(QuotaSyncProvider::GcpMemorystore(Arc::clone(pool))),
        EtpBackend::Upstash(pool) => Ok(QuotaSyncProvider::Upstash(Arc::clone(pool))),
        EtpBackend::Postgres(pool) => Ok(QuotaSyncProvider::Postgres(Arc::clone(pool))),
        EtpBackend::MySql(pool) => Ok(QuotaSyncProvider::MySql(Arc::clone(pool))),
        EtpBackend::DynamoDb(pool) => Ok(QuotaSyncProvider::DynamoDb(Arc::clone(pool))),
        _ => Err(PluginError::Config(format!(
            "Plugin '{}' (openai_token_quota) requires a supported SoT ETP (redis, valkey, dragonfly, aws_elasticache, gcp_memorystore, upstash, postgres, mysql, dynamodb) for etp_id '{}', got '{}'",
            plugin_id,
            etp_id.unwrap_or(""),
            instance.kind
        ))),
    }
}

pub(crate) async fn run_sync_loop(
    params: QuotaSyncParams,
    shutdown: watch::Receiver<bool>,
) -> Result<(), PluginError> {
    match params.provider {
        QuotaSyncProvider::Redis(etp) => {
            redis::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::Valkey(etp) => {
            valkey::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::Dragonfly(etp) => {
            dragonfly::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::AwsElastiCache(etp) => {
            aws_elasticache::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::GcpMemorystore(etp) => {
            gcp_memorystore::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::Upstash(etp) => {
            upstash::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::Postgres(etp) => {
            postgres::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::MySql(etp) => {
            mysql::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
        QuotaSyncProvider::DynamoDb(etp) => {
            dynamodb::sync::run_quota_sync(
                params.plugin_id,
                etp,
                params.arena,
                params.notify,
                params.connected,
                params.micro_quota_batch,
                params.batch_users,
                params.sync_interval_ms,
                params.task_weight,
                shutdown,
            )
            .await
        }
    }
}
