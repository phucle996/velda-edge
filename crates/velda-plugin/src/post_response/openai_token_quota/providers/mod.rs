pub mod aws_elasticache;
pub mod dragonfly;
pub mod dynamodb;
pub mod gcp_memorystore;
pub mod mysql;
pub mod postgres;
pub mod redis;
pub mod upstash;
pub mod valkey;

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
pub enum QuotaSyncProvider {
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

pub struct QuotaSyncParams {
    pub plugin_id: String,
    pub arena: Arc<SharedUsageArena>,
    pub notify: Arc<Notify>,
    pub connected: Arc<AtomicBool>,
    pub provider: QuotaSyncProvider,
    pub micro_quota_batch: u64,
    pub batch_users: usize,
    pub sync_interval_ms: u64,
    pub task_weight: u32,
}

pub fn from_etp_instance(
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

pub async fn run_sync_loop(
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
