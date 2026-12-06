use serde::{Deserialize, Serialize};

use crate::config::{EtpEntryConfig, EtpKind, EtpPoolSettings};
use crate::connect::EtpTransportSecurity;
use crate::error::EtpError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsdFlavor {
    #[default]
    Standard,
    DogStatsd,
}

impl StatsdFlavor {
    pub fn parse(raw: &str) -> Result<Self, EtpError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" | "statsd" => Ok(Self::Standard),
            "dogstatsd" | "dog_statsd" | "datadog" => Ok(Self::DogStatsd),
            other => Err(EtpError::Config(format!(
                "Unsupported StatsD flavor '{other}'; expected standard or dogstatsd"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsdEtpConfig {
    pub id: String,
    pub endpoint: String,
    pub host: String,
    pub port: u16,
    pub flavor: StatsdFlavor,
    pub prefix: Option<String>,
    pub pool: EtpPoolSettings,
}

impl StatsdEtpConfig {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        if entry.kind != EtpKind::Statsd {
            return Err(EtpError::KindMismatch {
                id: entry.id.clone(),
                expected: EtpKind::Statsd.as_str(),
                actual: entry.kind.as_str(),
            });
        }
        entry.validate()?;
        entry.require_security(&[EtpTransportSecurity::Plain])?;
        let (host, port) = entry.resolve_endpoint()?;
        let obj = entry.settings.as_object().ok_or_else(|| {
            EtpError::Config(format!(
                "StatsD ETP '{}' settings must be an object",
                entry.id
            ))
        })?;

        let endpoint = format!("{host}:{port}");

        let flavor = match obj
            .get("flavor")
            .or_else(|| obj.get("dialect"))
            .and_then(|v| v.as_str())
        {
            Some(raw) => StatsdFlavor::parse(raw)?,
            None => StatsdFlavor::Standard,
        };

        let prefix = obj
            .get("prefix")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        Ok(Self {
            id: entry.id.clone(),
            endpoint,
            host,
            port,
            flavor,
            prefix,
            pool: entry.pool.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EtpPoolSettings;

    #[test]
    fn statsd_config() {
        let cfg = StatsdEtpConfig::from_entry(&EtpEntryConfig {
            id: "sd-dialect".into(),
            kind: EtpKind::Statsd,
            security: EtpTransportSecurity::Plain,
            pool: EtpPoolSettings::default(),
            tls: None,
            settings: serde_json::json!({
                "host": "127.0.0.1",
                "port": 9125,
                "dialect": "dogstatsd",
                "prefix": "velda"
            }),
        })
        .unwrap();
        assert_eq!(cfg.flavor, StatsdFlavor::DogStatsd);
        assert_eq!(cfg.port, 9125);
        assert_eq!(cfg.prefix.as_deref(), Some("velda"));

        assert!(
            StatsdEtpConfig::from_entry(&EtpEntryConfig {
                id: "sd-tls".into(),
                kind: EtpKind::Statsd,
                security: EtpTransportSecurity::Tls,
                pool: EtpPoolSettings::default(),
                tls: None,
                settings: serde_json::json!({ "host": "127.0.0.1" }),
            })
            .is_err()
        );
    }
}
