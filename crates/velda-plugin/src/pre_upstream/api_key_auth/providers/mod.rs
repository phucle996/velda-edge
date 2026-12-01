//! Unified ETP Dispatcher across all 12 external API key backends (`api_key_auth::providers`).
//!
//! ```text
//!   validate_attached_etp(plugin_id, backend)
//!     └─► Accepts: Redis, Valkey, Dragonfly, AwsElastiCache, GcpMemorystore,
//!                  Upstash, DynamoDb, Postgres, MySql, Vault, AwsSecretsManager, S3
//!
//!   lookup_api_key(backend, params, &sha256_hex64) -> (Option<u64>, ColdOutcome)
//! ```

use std::time::Duration;

use velda_etp::{EtpBackend, EtpInstance};

use super::cache::ColdOutcome;
use crate::error::PluginError;

pub mod aws_elasticache;
pub mod aws_secrets_manager;
pub mod dragonfly;
pub mod dynamodb;
pub mod gcp_memorystore;
pub mod http;
pub mod mysql;
pub mod postgres;
pub mod record;
pub mod redis;
pub mod resp_kv;
pub mod s3;
pub mod upstash;
pub mod valkey;
pub mod vault;

/// Immutable runtime parameters controlling external ETP lookup behavior.
#[derive(Debug, Clone)]
pub struct ApiKeyCallParams {
    pub key_prefix: Box<str>,
    pub table_name: Box<str>,
    pub request_timeout: Duration,
}

/// Verifies at config sync / boot time that the attached `EtpBackend` is one of the
/// 12 supported API key storage providers.
pub fn validate_attached_etp(plugin_id: &str, instance: &EtpInstance) -> Result<(), PluginError> {
    match &instance.backend {
        EtpBackend::Redis(_)
        | EtpBackend::Valkey(_)
        | EtpBackend::Dragonfly(_)
        | EtpBackend::AwsElastiCache(_)
        | EtpBackend::GcpMemorystore(_)
        | EtpBackend::Upstash(_)
        | EtpBackend::DynamoDb(_)
        | EtpBackend::Postgres(_)
        | EtpBackend::MySql(_)
        | EtpBackend::Vault(_)
        | EtpBackend::AwsSecretsManager(_)
        | EtpBackend::S3(_) => Ok(()),
        _ => Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' (api_key_auth) attached unsupported ETP '{}' of kind '{}'",
            instance.id, instance.kind
        ))),
    }
}

/// Dispatches a cold-miss or stale-revalidation key lookup against the attached `EtpBackend`.
pub async fn lookup_api_key(
    backend: &EtpBackend,
    params: &ApiKeyCallParams,
    key_hex: &[u8; 64],
) -> (Option<u64>, ColdOutcome) {
    let timeout = params.request_timeout;
    match backend {
        EtpBackend::Redis(etp) => redis::lookup(etp, &params.key_prefix, key_hex, timeout).await,
        EtpBackend::Valkey(etp) => valkey::lookup(etp, &params.key_prefix, key_hex, timeout).await,
        EtpBackend::Dragonfly(etp) => {
            dragonfly::lookup(etp, &params.key_prefix, key_hex, timeout).await
        }
        EtpBackend::AwsElastiCache(etp) => {
            aws_elasticache::lookup(etp, &params.key_prefix, key_hex, timeout).await
        }
        EtpBackend::GcpMemorystore(etp) => {
            gcp_memorystore::lookup(etp, &params.key_prefix, key_hex, timeout).await
        }
        EtpBackend::Upstash(etp) => {
            upstash::lookup(etp, &params.key_prefix, key_hex, timeout).await
        }
        EtpBackend::DynamoDb(etp) => {
            dynamodb::lookup(
                etp,
                &params.key_prefix,
                &params.table_name,
                key_hex,
                timeout,
            )
            .await
        }
        EtpBackend::Postgres(etp) => {
            postgres::lookup(etp, &params.table_name, key_hex, timeout).await
        }
        EtpBackend::MySql(etp) => mysql::lookup(etp, &params.table_name, key_hex, timeout).await,
        EtpBackend::Vault(etp) => vault::lookup(etp, &params.key_prefix, key_hex, timeout).await,
        EtpBackend::AwsSecretsManager(etp) => {
            aws_secrets_manager::lookup(etp, &params.key_prefix, key_hex, timeout).await
        }
        EtpBackend::S3(etp) => s3::lookup(etp, &params.key_prefix, key_hex, timeout).await,
        _ => {
            tracing::error!(
                target: "velda_plugin::api_key_auth",
                "api_key_auth received unsupported ETP backend"
            );
            (None, ColdOutcome::Unavailable)
        }
    }
}
