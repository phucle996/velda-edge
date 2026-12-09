use serde::{Deserialize, Serialize};

use crate::config::{
    EtpEntryConfig, EtpKind, EtpPoolSettings, format_host_header, read_base_path,
    synthesize_endpoint_uri,
};
use crate::connect::{EtpTlsConfig, EtpTransportSecurity};
use crate::error::EtpError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaasEtpConfig {
    pub id: String,
    pub kind: EtpKind,
    pub endpoint: String,
    pub host: String,
    pub port: u16,
    pub host_header: String,
    pub base_path: String,
    pub region: Option<String>,
    pub account_id: Option<String>,
    pub project_id: Option<String>,
    pub namespace: Option<String>,
    pub default_function: Option<String>,
    pub qualifier: Option<String>,
    pub service_host: Option<String>,
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub session_token: Option<String>,
    pub api_key: Option<String>,
    pub api_key_header: Option<String>,
    pub bearer_token: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub hmac_secret: Option<String>,
    pub hmac_header: Option<String>,
    pub web_action: bool,
    pub custom_headers: Vec<(String, String)>,
    pub pool: EtpPoolSettings,
    pub tls: Option<EtpTlsConfig>,
}

impl FaasEtpConfig {
    pub fn from_entry(entry: &EtpEntryConfig, expected_kind: EtpKind) -> Result<Self, EtpError> {
        if entry.kind != expected_kind {
            return Err(EtpError::KindMismatch {
                id: entry.id.clone(),
                expected: expected_kind.as_str(),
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
                "{} ETP '{}' settings must be an object",
                expected_kind.as_str(),
                entry.id
            ))
        })?;

        let is_tls = entry.is_tls_transport();
        let raw_base_path = read_base_path(obj, &entry.id)?;
        let base_path = if raw_base_path.is_empty() {
            match expected_kind {
                EtpKind::AzureFunctions => "/api".to_string(),
                EtpKind::SupabaseEdge => "/functions/v1".to_string(),
                EtpKind::NetlifyFunctions => "/.netlify/functions".to_string(),
                _ => String::new(),
            }
        } else {
            raw_base_path
        };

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

        let region = opt_str("region").or_else(|| match expected_kind {
            EtpKind::AwsLambda => Some("us-east-1".to_string()),
            EtpKind::AlibabaFc => Some("cn-hangzhou".to_string()),
            EtpKind::TencentScf => Some("ap-guangzhou".to_string()),
            _ => None,
        });

        let namespace = opt_str("namespace").or_else(|| match expected_kind {
            EtpKind::OpenWhisk => Some("_".to_string()),
            _ => None,
        });

        let api_key_header = opt_str("api_key_header").or_else(|| match expected_kind {
            EtpKind::AzureFunctions => Some("x-functions-key".to_string()),
            EtpKind::VercelFunctions => Some("x-vercel-protection-bypass".to_string()),
            EtpKind::SupabaseEdge => Some("apikey".to_string()),
            EtpKind::FastlyCompute => Some("Fastly-Key".to_string()),
            EtpKind::HttpFaas => Some("X-Api-Key".to_string()),
            _ => None,
        });

        let hmac_header = opt_str("hmac_header").or_else(|| match expected_kind {
            EtpKind::OpenFaaS => Some("X-Hub-Signature".to_string()),
            EtpKind::HttpFaas => Some("X-Signature-256".to_string()),
            _ => None,
        });

        let web_action = obj
            .get("web_action")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mut custom_headers = Vec::new();
        if let Some(hdrs) = obj.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in hdrs {
                if let Some(vs) = v.as_str() {
                    custom_headers.push((k.clone(), vs.to_string()));
                }
            }
        }

        let service_host = opt_str("service_host");
        if expected_kind == EtpKind::Knative && service_host.is_none() {
            return Err(EtpError::Config(format!(
                "knative ETP '{}' requires non-empty 'service_host' (e.g. my-fn.default.example.com)",
                entry.id
            )));
        }

        Ok(Self {
            id: entry.id.clone(),
            kind: expected_kind,
            endpoint,
            host,
            port,
            host_header,
            base_path,
            region,
            account_id: opt_str("account_id"),
            project_id: opt_str("project_id"),
            namespace,
            default_function: opt_str("default_function"),
            qualifier: opt_str("qualifier"),
            service_host,
            access_key_id: opt_str("access_key_id"),
            secret_access_key: opt_str("secret_access_key"),
            session_token: opt_str("session_token"),
            api_key: opt_str("api_key"),
            api_key_header,
            bearer_token: opt_str("bearer_token"),
            client_id: opt_str("client_id"),
            client_secret: opt_str("client_secret"),
            username: opt_str("username"),
            password: opt_str("password"),
            hmac_secret: opt_str("hmac_secret"),
            hmac_header,
            web_action,
            custom_headers,
            pool: entry.pool.clone(),
            tls: entry.effective_tls(),
        })
    }
}

macro_rules! define_faas_etp {
    ($etp:ident, $kind:ident) => {
        use std::fmt;
        use std::sync::Arc;

        use crate::config::{EtpEntryConfig, EtpKind};
        use crate::error::EtpError;
        use crate::faas::FaasEtpConfig;
        use crate::stream_pool::{StreamLease, StreamPool};

        pub struct $etp {
            pub config: FaasEtpConfig,
            pub pool: Arc<StreamPool>,
        }

        impl fmt::Debug for $etp {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($etp))
                    .field("id", &self.config.id)
                    .field("endpoint", &self.config.endpoint)
                    .finish()
            }
        }

        impl $etp {
            pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
                let cfg = FaasEtpConfig::from_entry(entry, EtpKind::$kind)?;
                let pool = Arc::new(StreamPool::new(
                    &cfg.id,
                    &cfg.host,
                    cfg.port,
                    cfg.tls.as_ref(),
                    &cfg.pool,
                )?);
                Ok(Self { config: cfg, pool })
            }

            pub async fn warm(&self) -> Result<(), EtpError> {
                self.pool.warm().await
            }

            #[inline]
            pub async fn acquire(&self) -> Result<StreamLease, EtpError> {
                self.pool.acquire().await
            }
        }
    };
}

pub(crate) use define_faas_etp;

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(kind: EtpKind, settings: serde_json::Value) -> EtpEntryConfig {
        EtpEntryConfig {
            id: format!("faas-{}", kind.as_str()),
            kind,
            security: EtpTransportSecurity::Tls,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings,
        }
    }

    #[test]
    fn faas_config_defaults() {
        let lambda = FaasEtpConfig::from_entry(
            &make_entry(
                EtpKind::AwsLambda,
                serde_json::json!({
                    "region": "ap-southeast-1",
                    "access_key_id": "AKIA_TEST",
                    "secret_access_key": "SECRET_TEST",
                    "default_function": "order-processor"
                }),
            ),
            EtpKind::AwsLambda,
        )
        .unwrap();
        assert_eq!(lambda.host, "lambda.ap-southeast-1.amazonaws.com");
        assert_eq!(lambda.port, 443);
        assert_eq!(lambda.region.as_deref(), Some("ap-southeast-1"));
        assert_eq!(lambda.default_function.as_deref(), Some("order-processor"));

        let gcf = FaasEtpConfig::from_entry(
            &make_entry(
                EtpKind::GcpCloudFunctions,
                serde_json::json!({
                    "region": "us-central1",
                    "project_id": "velda-prod"
                }),
            ),
            EtpKind::GcpCloudFunctions,
        )
        .unwrap();
        assert_eq!(gcf.host, "us-central1-velda-prod.cloudfunctions.net");

        let azure = FaasEtpConfig::from_entry(
            &make_entry(
                EtpKind::AzureFunctions,
                serde_json::json!({
                    "host": "velda-fn.azurewebsites.net",
                    "api_key": "fn-key-1"
                }),
            ),
            EtpKind::AzureFunctions,
        )
        .unwrap();
        assert_eq!(azure.base_path, "/api");
        assert_eq!(azure.api_key_header.as_deref(), Some("x-functions-key"));

        let knative_err = FaasEtpConfig::from_entry(
            &make_entry(
                EtpKind::Knative,
                serde_json::json!({ "host": "activator.knative-serving.svc.cluster.local" }),
            ),
            EtpKind::Knative,
        );
        assert!(knative_err.is_err());
    }
}
