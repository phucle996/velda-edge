use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::config::{
    EtpEntryConfig, EtpKind, EtpPoolSettings, format_host_header, read_base_path,
    synthesize_endpoint_uri,
};
use crate::connect::{EtpTlsConfig, EtpTransportSecurity};
use crate::error::EtpError;
use crate::stream_pool::{StreamLease, StreamPool};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpFaasEtpConfig {
    pub id: String,
    pub endpoint: String,
    pub host: String,
    pub port: u16,
    pub host_header: String,
    pub base_path: String,
    pub default_function: Option<String>,
    pub bearer_token: Option<String>,
    pub api_key: Option<String>,
    pub api_key_header: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub hmac_secret: Option<String>,
    pub hmac_header: String,
    pub custom_headers: Vec<(String, String)>,
    pub pool: EtpPoolSettings,
    pub tls: Option<EtpTlsConfig>,
}

impl HttpFaasEtpConfig {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        if entry.kind != EtpKind::HttpFaas {
            return Err(EtpError::KindMismatch {
                id: entry.id.clone(),
                expected: EtpKind::HttpFaas.as_str(),
                actual: entry.kind.as_str(),
            });
        }
        entry.validate()?;
        entry.require_security(&[
            EtpTransportSecurity::Plain,
            EtpTransportSecurity::Tls,
            EtpTransportSecurity::Mtls,
        ])?;

        let (host, port) = entry.resolve_endpoint()?;
        let obj = entry.settings.as_object().ok_or_else(|| {
            EtpError::Config(format!(
                "http_faas ETP '{}' settings must be an object",
                entry.id
            ))
        })?;

        let is_tls = entry.is_tls_transport();
        let base_path = read_base_path(obj, &entry.id)?;
        let scheme = if is_tls { "https" } else { "http" };
        let endpoint = synthesize_endpoint_uri(scheme, &host, port, &base_path);
        let host_header = format_host_header(&host, port, is_tls);

        let opt_str = |key: &str| -> Option<String> {
            obj.get(key)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };

        let mut custom_headers = Vec::new();
        if let Some(hdrs) = obj.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in hdrs {
                if let Some(vs) = v.as_str() {
                    custom_headers.push((k.clone(), vs.to_string()));
                }
            }
        }

        Ok(Self {
            id: entry.id.clone(),
            endpoint,
            host,
            port,
            host_header,
            base_path,
            default_function: opt_str("default_function"),
            bearer_token: opt_str("bearer_token"),
            api_key: opt_str("api_key"),
            api_key_header: opt_str("api_key_header").unwrap_or_else(|| "X-Api-Key".to_string()),
            username: opt_str("username"),
            password: opt_str("password"),
            hmac_secret: opt_str("hmac_secret"),
            hmac_header: opt_str("hmac_header").unwrap_or_else(|| "X-Signature-256".to_string()),
            custom_headers,
            pool: entry.pool.clone(),
            tls: entry.effective_tls(),
        })
    }
}

pub struct HttpFaasEtp {
    pub config: HttpFaasEtpConfig,
    pub pool: Arc<StreamPool>,
}

impl fmt::Debug for HttpFaasEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpFaasEtp")
            .field("id", &self.config.id)
            .field("endpoint", &self.config.endpoint)
            .finish()
    }
}

impl HttpFaasEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = HttpFaasEtpConfig::from_entry(entry)?;
        let pool = Arc::new(StreamPool::new(
            &config.id,
            &config.host,
            config.port,
            config.tls.as_ref(),
            &config.pool,
        )?);
        Ok(Self { config, pool })
    }

    pub async fn warm_lane(&self, lane: usize) -> Result<(), EtpError> {
        self.pool.warm_lane(lane).await
    }

    #[inline]
    pub fn reclaim_lane(&self, lane: usize) -> usize {
        self.pool.reclaim_lane(lane)
    }

    #[inline]
    pub async fn acquire(&self) -> Result<StreamLease, EtpError> {
        self.pool.acquire().await
    }

    #[inline]
    pub fn try_acquire(&self) -> Option<StreamLease> {
        self.pool.try_acquire()
    }
}
