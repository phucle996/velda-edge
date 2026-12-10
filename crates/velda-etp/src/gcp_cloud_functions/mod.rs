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
pub struct GcpCloudFunctionsEtpConfig {
    pub id: String,
    pub endpoint: String,
    pub host: String,
    pub port: u16,
    pub host_header: String,
    pub base_path: String,
    pub region: Option<String>,
    pub project_id: Option<String>,
    pub default_function: Option<String>,
    pub bearer_token: Option<String>,
    pub api_key: Option<String>,
    pub custom_headers: Vec<(String, String)>,
    pub pool: EtpPoolSettings,
    pub tls: Option<EtpTlsConfig>,
}

impl GcpCloudFunctionsEtpConfig {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        if entry.kind != EtpKind::GcpCloudFunctions {
            return Err(EtpError::KindMismatch {
                id: entry.id.clone(),
                expected: EtpKind::GcpCloudFunctions.as_str(),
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
                "gcp_cloud_functions ETP '{}' settings must be an object",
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
            region: opt_str("region"),
            project_id: opt_str("project_id"),
            default_function: opt_str("default_function"),
            bearer_token: opt_str("bearer_token"),
            api_key: opt_str("api_key"),
            custom_headers,
            pool: entry.pool.clone(),
            tls: entry.effective_tls(),
        })
    }
}

pub struct GcpCloudFunctionsEtp {
    pub config: GcpCloudFunctionsEtpConfig,
    pub pool: Arc<StreamPool>,
}

impl fmt::Debug for GcpCloudFunctionsEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcpCloudFunctionsEtp")
            .field("id", &self.config.id)
            .field("endpoint", &self.config.endpoint)
            .finish()
    }
}

impl GcpCloudFunctionsEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = GcpCloudFunctionsEtpConfig::from_entry(entry)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gcp_cloud_functions_config() {
        let entry = EtpEntryConfig {
            id: "gcf-main".into(),
            kind: EtpKind::GcpCloudFunctions,
            security: EtpTransportSecurity::Tls,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings: serde_json::json!({
                "region": "us-central1",
                "project_id": "velda-prod"
            }),
        };
        let cfg = GcpCloudFunctionsEtpConfig::from_entry(&entry).unwrap();
        assert_eq!(cfg.host, "us-central1-velda-prod.cloudfunctions.net");
    }
}
