use std::collections::HashMap;
use std::sync::Arc;

use crate::alibaba_fc::AlibabaFcEtp;
use crate::auth0::Auth0Etp;
use crate::authelia::AutheliaEtp;
use crate::aws_elasticache::AwsElastiCacheEtp;
use crate::aws_lambda::AwsLambdaEtp;
use crate::aws_secrets_manager::AwsSecretsManagerEtp;
use crate::azure_functions::AzureFunctionsEtp;
use crate::clickhouse::ClickHouseEtp;
use crate::cloudflare_workers::CloudflareWorkersEtp;
use crate::cognito::CognitoEtp;
use crate::config::{EtpEntryConfig, EtpKind};
use crate::deno_deploy::DenoDeployEtp;
use crate::dragonfly::DragonflyEtp;
use crate::dynamodb::DynamoDbEtp;
use crate::elasticsearch::ElasticsearchEtp;
use crate::entra_id::EntraIdEtp;
use crate::error::EtpError;
use crate::faas::FaasEtpConfig;
use crate::fastly_compute::FastlyComputeEtp;
use crate::gcp_cloud_functions::GcpCloudFunctionsEtp;
use crate::gcp_cloud_run::GcpCloudRunEtp;
use crate::gcp_memorystore::GcpMemorystoreEtp;
use crate::http_faas::HttpFaasEtp;
use crate::hydra::HydraEtp;
use crate::kafka::KafkaEtp;
use crate::keycloak::KeycloakEtp;
use crate::knative::KnativeEtp;
use crate::loki::LokiEtp;
use crate::memcached::MemcachedEtp;
use crate::mysql::MysqlEtp;
use crate::nats::NatsEtp;
use crate::netlify_functions::NetlifyFunctionsEtp;
use crate::oidc::OidcEtp;
use crate::okta::OktaEtp;
use crate::openfaas::OpenFaaSEtp;
use crate::openwhisk::OpenWhiskEtp;
use crate::otlp::OtlpEtp;
use crate::postgres::PostgresEtp;
use crate::redis::RedisEtp;
use crate::s3::S3Etp;
use crate::statsd::StatsdEtp;
use crate::stream_pool::StreamPool;
use crate::supabase_edge::SupabaseEdgeEtp;
use crate::tencent_scf::TencentScfEtp;
use crate::upstash::UpstashEtp;
use crate::valkey::ValkeyEtp;
use crate::vault::VaultEtp;
use crate::vercel_functions::VercelFunctionsEtp;

#[derive(Debug, Clone)]
pub enum EtpBackend {
    Redis(Arc<RedisEtp>),
    Valkey(Arc<ValkeyEtp>),
    Dragonfly(Arc<DragonflyEtp>),
    AwsElastiCache(Arc<AwsElastiCacheEtp>),
    GcpMemorystore(Arc<GcpMemorystoreEtp>),
    Upstash(Arc<UpstashEtp>),
    ClickHouse(Arc<ClickHouseEtp>),
    S3(Arc<S3Etp>),
    Loki(Arc<LokiEtp>),
    Elasticsearch(Arc<ElasticsearchEtp>),
    Otlp(Arc<OtlpEtp>),
    Kafka(Arc<KafkaEtp>),
    Statsd(Arc<StatsdEtp>),
    Vault(Arc<VaultEtp>),
    AwsSecretsManager(Arc<AwsSecretsManagerEtp>),
    Keycloak(Arc<KeycloakEtp>),
    Hydra(Arc<HydraEtp>),
    Authelia(Arc<AutheliaEtp>),
    Okta(Arc<OktaEtp>),
    Auth0(Arc<Auth0Etp>),
    EntraId(Arc<EntraIdEtp>),
    Cognito(Arc<CognitoEtp>),
    Oidc(Arc<OidcEtp>),
    DynamoDb(Arc<DynamoDbEtp>),
    Memcached(Arc<MemcachedEtp>),
    Postgres(Arc<PostgresEtp>),
    MySql(Arc<MysqlEtp>),
    Nats(Arc<NatsEtp>),
    AwsLambda(Arc<AwsLambdaEtp>),
    GcpCloudFunctions(Arc<GcpCloudFunctionsEtp>),
    GcpCloudRun(Arc<GcpCloudRunEtp>),
    AzureFunctions(Arc<AzureFunctionsEtp>),
    CloudflareWorkers(Arc<CloudflareWorkersEtp>),
    VercelFunctions(Arc<VercelFunctionsEtp>),
    SupabaseEdge(Arc<SupabaseEdgeEtp>),
    DenoDeploy(Arc<DenoDeployEtp>),
    FastlyCompute(Arc<FastlyComputeEtp>),
    NetlifyFunctions(Arc<NetlifyFunctionsEtp>),
    OpenWhisk(Arc<OpenWhiskEtp>),
    OpenFaaS(Arc<OpenFaaSEtp>),
    Knative(Arc<KnativeEtp>),
    AlibabaFc(Arc<AlibabaFcEtp>),
    TencentScf(Arc<TencentScfEtp>),
    HttpFaas(Arc<HttpFaasEtp>),
}

impl EtpBackend {
    pub fn as_faas(&self) -> Option<(&FaasEtpConfig, &Arc<StreamPool>)> {
        match self {
            Self::AwsLambda(e) => Some((&e.config, &e.pool)),
            Self::GcpCloudFunctions(e) => Some((&e.config, &e.pool)),
            Self::GcpCloudRun(e) => Some((&e.config, &e.pool)),
            Self::AzureFunctions(e) => Some((&e.config, &e.pool)),
            Self::CloudflareWorkers(e) => Some((&e.config, &e.pool)),
            Self::VercelFunctions(e) => Some((&e.config, &e.pool)),
            Self::SupabaseEdge(e) => Some((&e.config, &e.pool)),
            Self::DenoDeploy(e) => Some((&e.config, &e.pool)),
            Self::FastlyCompute(e) => Some((&e.config, &e.pool)),
            Self::NetlifyFunctions(e) => Some((&e.config, &e.pool)),
            Self::OpenWhisk(e) => Some((&e.config, &e.pool)),
            Self::OpenFaaS(e) => Some((&e.config, &e.pool)),
            Self::Knative(e) => Some((&e.config, &e.pool)),
            Self::AlibabaFc(e) => Some((&e.config, &e.pool)),
            Self::TencentScf(e) => Some((&e.config, &e.pool)),
            Self::HttpFaas(e) => Some((&e.config, &e.pool)),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct EtpInstance {
    pub id: String,
    pub kind: EtpKind,
    pub fingerprint: u64,
    pub config: EtpEntryConfig,
    pub backend: EtpBackend,
}

#[derive(Debug, Clone, Default)]
pub struct EtpRegistry {
    pub entries: HashMap<String, Arc<EtpInstance>>,
}

pub fn build_instance(config: &EtpEntryConfig) -> Result<EtpInstance, EtpError> {
    config.validate()?;
    let backend = match config.kind {
        EtpKind::Redis => EtpBackend::Redis(Arc::new(RedisEtp::from_entry(config)?)),
        EtpKind::ClickHouse => EtpBackend::ClickHouse(Arc::new(ClickHouseEtp::from_entry(config)?)),
        EtpKind::S3 => EtpBackend::S3(Arc::new(S3Etp::from_entry(config)?)),
        EtpKind::Loki => EtpBackend::Loki(Arc::new(LokiEtp::from_entry(config)?)),
        EtpKind::Elasticsearch => {
            EtpBackend::Elasticsearch(Arc::new(ElasticsearchEtp::from_entry(config)?))
        }
        EtpKind::Otlp => EtpBackend::Otlp(Arc::new(OtlpEtp::from_entry(config)?)),
        EtpKind::Kafka => EtpBackend::Kafka(Arc::new(KafkaEtp::from_entry(config)?)),
        EtpKind::Statsd => EtpBackend::Statsd(Arc::new(StatsdEtp::from_entry(config)?)),
        EtpKind::Vault => EtpBackend::Vault(Arc::new(VaultEtp::from_entry(config)?)),
        EtpKind::AwsSecretsManager => {
            EtpBackend::AwsSecretsManager(Arc::new(AwsSecretsManagerEtp::from_entry(config)?))
        }
        EtpKind::Keycloak => EtpBackend::Keycloak(Arc::new(KeycloakEtp::from_entry(config)?)),
        EtpKind::Hydra => EtpBackend::Hydra(Arc::new(HydraEtp::from_entry(config)?)),
        EtpKind::Authelia => EtpBackend::Authelia(Arc::new(AutheliaEtp::from_entry(config)?)),
        EtpKind::Okta => EtpBackend::Okta(Arc::new(OktaEtp::from_entry(config)?)),
        EtpKind::Auth0 => EtpBackend::Auth0(Arc::new(Auth0Etp::from_entry(config)?)),
        EtpKind::EntraId => EtpBackend::EntraId(Arc::new(EntraIdEtp::from_entry(config)?)),
        EtpKind::Cognito => EtpBackend::Cognito(Arc::new(CognitoEtp::from_entry(config)?)),
        EtpKind::Oidc => EtpBackend::Oidc(Arc::new(OidcEtp::from_entry(config)?)),
        EtpKind::DynamoDb => EtpBackend::DynamoDb(Arc::new(DynamoDbEtp::from_entry(config)?)),
        EtpKind::Memcached => EtpBackend::Memcached(Arc::new(MemcachedEtp::from_entry(config)?)),
        EtpKind::Postgres => EtpBackend::Postgres(Arc::new(PostgresEtp::from_entry(config)?)),
        EtpKind::MySql => EtpBackend::MySql(Arc::new(MysqlEtp::from_entry(config)?)),
        EtpKind::Nats => EtpBackend::Nats(Arc::new(NatsEtp::from_entry(config)?)),
        EtpKind::Valkey => EtpBackend::Valkey(Arc::new(ValkeyEtp::from_entry(config)?)),
        EtpKind::Dragonfly => EtpBackend::Dragonfly(Arc::new(DragonflyEtp::from_entry(config)?)),
        EtpKind::AwsElastiCache => {
            EtpBackend::AwsElastiCache(Arc::new(AwsElastiCacheEtp::from_entry(config)?))
        }
        EtpKind::GcpMemorystore => {
            EtpBackend::GcpMemorystore(Arc::new(GcpMemorystoreEtp::from_entry(config)?))
        }
        EtpKind::Upstash => EtpBackend::Upstash(Arc::new(UpstashEtp::from_entry(config)?)),
        EtpKind::AwsLambda => EtpBackend::AwsLambda(Arc::new(AwsLambdaEtp::from_entry(config)?)),
        EtpKind::GcpCloudFunctions => {
            EtpBackend::GcpCloudFunctions(Arc::new(GcpCloudFunctionsEtp::from_entry(config)?))
        }
        EtpKind::GcpCloudRun => {
            EtpBackend::GcpCloudRun(Arc::new(GcpCloudRunEtp::from_entry(config)?))
        }
        EtpKind::AzureFunctions => {
            EtpBackend::AzureFunctions(Arc::new(AzureFunctionsEtp::from_entry(config)?))
        }
        EtpKind::CloudflareWorkers => {
            EtpBackend::CloudflareWorkers(Arc::new(CloudflareWorkersEtp::from_entry(config)?))
        }
        EtpKind::VercelFunctions => {
            EtpBackend::VercelFunctions(Arc::new(VercelFunctionsEtp::from_entry(config)?))
        }
        EtpKind::SupabaseEdge => {
            EtpBackend::SupabaseEdge(Arc::new(SupabaseEdgeEtp::from_entry(config)?))
        }
        EtpKind::DenoDeploy => EtpBackend::DenoDeploy(Arc::new(DenoDeployEtp::from_entry(config)?)),
        EtpKind::FastlyCompute => {
            EtpBackend::FastlyCompute(Arc::new(FastlyComputeEtp::from_entry(config)?))
        }
        EtpKind::NetlifyFunctions => {
            EtpBackend::NetlifyFunctions(Arc::new(NetlifyFunctionsEtp::from_entry(config)?))
        }
        EtpKind::OpenWhisk => EtpBackend::OpenWhisk(Arc::new(OpenWhiskEtp::from_entry(config)?)),
        EtpKind::OpenFaaS => EtpBackend::OpenFaaS(Arc::new(OpenFaaSEtp::from_entry(config)?)),
        EtpKind::Knative => EtpBackend::Knative(Arc::new(KnativeEtp::from_entry(config)?)),
        EtpKind::AlibabaFc => EtpBackend::AlibabaFc(Arc::new(AlibabaFcEtp::from_entry(config)?)),
        EtpKind::TencentScf => EtpBackend::TencentScf(Arc::new(TencentScfEtp::from_entry(config)?)),
        EtpKind::HttpFaas => EtpBackend::HttpFaas(Arc::new(HttpFaasEtp::from_entry(config)?)),
    };

    Ok(EtpInstance {
        id: config.id.clone(),
        kind: config.kind,
        fingerprint: config.fingerprint(),
        config: config.clone(),
        backend,
    })
}

pub fn build_registry(configs: &[EtpEntryConfig]) -> Result<EtpRegistry, EtpError> {
    let mut entries = HashMap::with_capacity(configs.len());

    for cfg in configs {
        if entries.contains_key(&cfg.id) {
            return Err(EtpError::Config(format!(
                "Duplicate ETP entry id '{}'",
                cfg.id
            )));
        }
        let instance = Arc::new(build_instance(cfg)?);
        entries.insert(cfg.id.clone(), instance);
    }

    Ok(EtpRegistry { entries })
}

pub async fn warm_instance(inst: &EtpInstance) -> Result<(), EtpError> {
    match &inst.backend {
        EtpBackend::Redis(pool) => pool.warm().await,
        EtpBackend::ClickHouse(pool) => pool.warm().await,
        EtpBackend::S3(pool) => pool.warm().await,
        EtpBackend::Loki(pool) => pool.warm().await,
        EtpBackend::Elasticsearch(pool) => pool.warm().await,
        EtpBackend::Otlp(pool) => pool.warm().await,
        EtpBackend::Kafka(pool) => pool.warm().await,
        EtpBackend::Statsd(pool) => pool.warm().await,
        EtpBackend::Vault(pool) => pool.warm().await,
        EtpBackend::AwsSecretsManager(pool) => pool.warm().await,
        EtpBackend::Keycloak(pool) => pool.warm().await,
        EtpBackend::Hydra(pool) => pool.warm().await,
        EtpBackend::Authelia(pool) => pool.warm().await,
        EtpBackend::Okta(pool) => pool.warm().await,
        EtpBackend::Auth0(pool) => pool.warm().await,
        EtpBackend::EntraId(pool) => pool.warm().await,
        EtpBackend::Cognito(pool) => pool.warm().await,
        EtpBackend::Oidc(pool) => pool.warm().await,
        EtpBackend::DynamoDb(pool) => pool.warm().await,
        EtpBackend::Memcached(pool) => pool.warm().await,
        EtpBackend::Postgres(pool) => pool.warm().await,
        EtpBackend::MySql(pool) => pool.warm().await,
        EtpBackend::Nats(pool) => pool.warm().await,
        EtpBackend::Valkey(pool) => pool.warm().await,
        EtpBackend::Dragonfly(pool) => pool.warm().await,
        EtpBackend::AwsElastiCache(pool) => pool.warm().await,
        EtpBackend::GcpMemorystore(pool) => pool.warm().await,
        EtpBackend::Upstash(pool) => pool.warm().await,
        EtpBackend::AwsLambda(pool) => pool.warm().await,
        EtpBackend::GcpCloudFunctions(pool) => pool.warm().await,
        EtpBackend::GcpCloudRun(pool) => pool.warm().await,
        EtpBackend::AzureFunctions(pool) => pool.warm().await,
        EtpBackend::CloudflareWorkers(pool) => pool.warm().await,
        EtpBackend::VercelFunctions(pool) => pool.warm().await,
        EtpBackend::SupabaseEdge(pool) => pool.warm().await,
        EtpBackend::DenoDeploy(pool) => pool.warm().await,
        EtpBackend::FastlyCompute(pool) => pool.warm().await,
        EtpBackend::NetlifyFunctions(pool) => pool.warm().await,
        EtpBackend::OpenWhisk(pool) => pool.warm().await,
        EtpBackend::OpenFaaS(pool) => pool.warm().await,
        EtpBackend::Knative(pool) => pool.warm().await,
        EtpBackend::AlibabaFc(pool) => pool.warm().await,
        EtpBackend::TencentScf(pool) => pool.warm().await,
        EtpBackend::HttpFaas(pool) => pool.warm().await,
    }
}

pub async fn warm_all(registry: &EtpRegistry) -> Result<(), EtpError> {
    for inst in registry.entries.values() {
        warm_instance(inst).await?;
    }
    Ok(())
}

pub fn reconcile_with_new(
    current: &EtpRegistry,
    new_configs: &[EtpEntryConfig],
) -> Result<(EtpRegistry, Vec<Arc<EtpInstance>>), EtpError> {
    let mut new_entries = HashMap::with_capacity(new_configs.len());
    let mut newly_built = Vec::new();

    for cfg in new_configs {
        if new_entries.contains_key(&cfg.id) {
            return Err(EtpError::Config(format!(
                "Duplicate ETP entry id '{}'",
                cfg.id
            )));
        }

        let fp = cfg.fingerprint();
        if let Some(existing) = current.entries.get(&cfg.id)
            && existing.fingerprint == fp
        {
            new_entries.insert(cfg.id.clone(), Arc::clone(existing));
            continue;
        }

        let instance = Arc::new(build_instance(cfg)?);
        newly_built.push(Arc::clone(&instance));
        new_entries.insert(cfg.id.clone(), instance);
    }

    Ok((
        EtpRegistry {
            entries: new_entries,
        },
        newly_built,
    ))
}

pub async fn reconcile(
    current: &EtpRegistry,
    new_configs: &[EtpEntryConfig],
    prewarm: bool,
) -> Result<EtpRegistry, EtpError> {
    let (registry, newly_built) = reconcile_with_new(current, new_configs)?;
    if prewarm {
        for instance in &newly_built {
            warm_instance(instance).await?;
        }
    }
    Ok(registry)
}
