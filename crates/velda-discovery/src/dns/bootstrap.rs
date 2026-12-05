use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use crate::dns::normalize_host;
use crate::dns::server::DnsServerProvider;
use crate::error::{DiscoveryError, Result};

#[derive(Debug, Clone, Default)]
pub struct HostsFileSource {
    hosts_table: HashMap<String, Vec<IpAddr>>,
}

impl HostsFileSource {
    pub fn load_system() -> Self {
        Self::from_system().unwrap_or_default()
    }

    pub fn from_system() -> Result<Self> {
        Self::from_file("/etc/hosts")
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path_ref = path.as_ref();
        let content =
            fs::read_to_string(path_ref).map_err(|e| DiscoveryError::HostsParsingFailed {
                path: path_ref.to_string_lossy().into_owned(),
                reason: e.to_string(),
            })?;
        Ok(Self::from_content(&content))
    }

    pub fn from_content(content: &str) -> Self {
        let mut table = HashMap::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            let Some(ip) = parts.next().and_then(|s| s.parse::<IpAddr>().ok()) else {
                continue;
            };
            for hostname in parts {
                let entry: &mut Vec<IpAddr> = table.entry(hostname.to_lowercase()).or_default();
                if !entry.contains(&ip) {
                    entry.push(ip);
                }
            }
        }
        Self { hosts_table: table }
    }

    pub fn empty() -> Self {
        Self {
            hosts_table: HashMap::new(),
        }
    }

    pub fn lookup(&self, host: &str) -> Option<&[IpAddr]> {
        let key = normalize_host(host);
        self.hosts_table.get(key.as_ref()).map(Vec::as_slice)
    }

    pub fn len(&self) -> usize {
        self.hosts_table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hosts_table.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct ResolvConfServerProvider {
    nameservers: Vec<SocketAddr>,
}

impl ResolvConfServerProvider {
    pub fn load_system() -> Self {
        Self::from_system().unwrap_or_else(|_| Self::from_content("nameserver 127.0.0.1"))
    }

    pub fn from_system() -> Result<Self> {
        Self::from_file("/etc/resolv.conf")
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path_ref = path.as_ref();
        let content =
            fs::read_to_string(path_ref).map_err(|e| DiscoveryError::HostsParsingFailed {
                path: path_ref.to_string_lossy().into_owned(),
                reason: e.to_string(),
            })?;
        Ok(Self::from_content(&content))
    }

    pub fn from_content(content: &str) -> Self {
        let mut servers = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || trimmed.starts_with(';') || trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            let is_nameserver = parts
                .next()
                .is_some_and(|d| d.eq_ignore_ascii_case("nameserver"));
            if is_nameserver && let Some(ip) = parts.next().and_then(|s| s.parse::<IpAddr>().ok()) {
                servers.push(SocketAddr::new(ip, 53));
            }
        }
        Self {
            nameservers: servers,
        }
    }

    pub fn with_servers(servers: Vec<SocketAddr>) -> Self {
        Self {
            nameservers: servers,
        }
    }
}

impl Default for ResolvConfServerProvider {
    fn default() -> Self {
        Self::load_system()
    }
}

impl DnsServerProvider for ResolvConfServerProvider {
    fn servers(&self) -> &[SocketAddr] {
        &self.nameservers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_file_parse() {
        let sample = r#"
        # System loopback
        127.0.0.1   localhost localhost.localdomain
        ::1         localhost ip6-localhost
        10.0.0.42   api.internal user.service
        "#;

        let hosts = HostsFileSource::from_content(sample);
        assert_eq!(
            hosts.lookup("localhost"),
            Some(&["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()][..])
        );
        assert_eq!(
            hosts.lookup("api.internal"),
            Some(&["10.0.0.42".parse().unwrap()][..])
        );
        assert_eq!(
            hosts.lookup("user.service"),
            Some(&["10.0.0.42".parse().unwrap()][..])
        );
        assert_eq!(hosts.lookup("unknown.host"), None);
    }

    #[test]
    fn resolv_conf_parse() {
        let sample = r#"
        # System resolv.conf
        nameserver 10.96.0.10
        search default.svc.cluster.local svc.cluster.local
        options ndots:5
        nameserver 127.0.0.53
        "#;

        let provider = ResolvConfServerProvider::from_content(sample);
        let servers = provider.servers();
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0], "10.96.0.10:53".parse().unwrap());
        assert_eq!(servers[1], "127.0.0.53:53".parse().unwrap());
    }
}
