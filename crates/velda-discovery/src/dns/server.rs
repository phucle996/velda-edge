use std::fmt;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::dns::bootstrap::HostsFileSource;
use crate::dns::normalize_host;
use crate::error::{DiscoveryError, Result};

pub trait DnsServerProvider: Send + Sync + 'static {
    fn servers(&self) -> &[SocketAddr];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsServerTarget {
    Ip(SocketAddr),
    Host { host: String, port: u16 },
}

impl DnsServerTarget {
    pub fn from_ip(addr: SocketAddr) -> Self {
        Self::Ip(addr)
    }

    pub fn from_host_port(host: impl Into<String>, port: u16) -> Self {
        let host_str = host.into();
        if let Ok(ip) = host_str.parse::<IpAddr>() {
            Self::Ip(SocketAddr::new(ip, port))
        } else {
            Self::Host {
                host: host_str,
                port,
            }
        }
    }

    pub fn resolve(&self, hosts: Option<&HostsFileSource>) -> Result<SocketAddr> {
        let (host, port) = match self {
            Self::Ip(addr) => return Ok(*addr),
            Self::Host { host, port } => (host, *port),
        };

        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(SocketAddr::new(ip, port));
        }

        let key = normalize_host(host);
        if let Some(hosts_source) = hosts
            && let Some(&ip) = hosts_source
                .lookup(key.as_ref())
                .and_then(|ips| ips.first())
        {
            return Ok(SocketAddr::new(ip, port));
        }

        let addr_str = format!("{host}:{port}");
        let mut iter = addr_str.to_socket_addrs().map_err(|e| {
            DiscoveryError::ServerTargetResolutionFailed {
                target: addr_str.clone(),
                reason: format!("bootstrap resolution failed: {e}"),
            }
        })?;
        iter.next()
            .ok_or_else(|| DiscoveryError::ServerTargetResolutionFailed {
                target: addr_str,
                reason: "bootstrap DNS resolution returned no addresses".into(),
            })
    }

    pub async fn resolve_async(&self, hosts: Option<&HostsFileSource>) -> Result<SocketAddr> {
        let (host, port) = match self {
            Self::Ip(addr) => return Ok(*addr),
            Self::Host { host, port } => (host, *port),
        };

        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(SocketAddr::new(ip, port));
        }

        let key = normalize_host(host);
        if let Some(hosts_source) = hosts
            && let Some(&ip) = hosts_source
                .lookup(key.as_ref())
                .and_then(|ips| ips.first())
        {
            return Ok(SocketAddr::new(ip, port));
        }

        let target_label = format!("{host}:{port}");
        let mut iter = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| DiscoveryError::ServerTargetResolutionFailed {
                target: target_label.clone(),
                reason: format!("async bootstrap resolution failed: {e}"),
            })?;
        iter.next()
            .ok_or_else(|| DiscoveryError::ServerTargetResolutionFailed {
                target: target_label,
                reason: "async bootstrap DNS resolution returned no addresses".into(),
            })
    }
}

impl FromStr for DnsServerTarget {
    type Err = DiscoveryError;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let trimmed = s.trim();

        if let Ok(addr) = trimmed.parse::<SocketAddr>() {
            return Ok(Self::Ip(addr));
        }

        if let Some((host, port_str)) = trimmed.rsplit_once(':') {
            let port = port_str.parse::<u16>().map_err(|e| {
                DiscoveryError::ServerTargetResolutionFailed {
                    target: s.to_string(),
                    reason: format!("invalid port '{port_str}': {e}"),
                }
            })?;
            let clean_host = host.trim_matches(|c| c == '[' || c == ']');
            if clean_host.is_empty() {
                return Err(DiscoveryError::ServerTargetResolutionFailed {
                    target: s.to_string(),
                    reason: "host portion cannot be empty".into(),
                });
            }
            if let Ok(ip) = clean_host.parse::<IpAddr>() {
                return Ok(Self::Ip(SocketAddr::new(ip, port)));
            }
            return Ok(Self::Host {
                host: clean_host.to_string(),
                port,
            });
        }

        Err(DiscoveryError::ServerTargetResolutionFailed {
            target: s.to_string(),
            reason: "port is strictly required for DNS server (expected 'host:port' or 'ip:port')"
                .into(),
        })
    }
}

impl fmt::Display for DnsServerTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ip(addr) => write!(f, "{}", addr),
            Self::Host { host, port } => write!(f, "{}:{}", host, port),
        }
    }
}

impl Serialize for DnsServerTarget {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Ip(addr) => serializer.serialize_str(&addr.to_string()),
            Self::Host { host, port } => {
                #[derive(Serialize)]
                struct Helper<'a> {
                    host: &'a str,
                    port: u16,
                }
                Helper { host, port: *port }.serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for DnsServerTarget {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Helper {
            Structured { host: String, port: u16 },
            AddressObject { address: String },
            Text(String),
        }

        match Helper::deserialize(deserializer)? {
            Helper::Structured { host, port } => Ok(Self::from_host_port(host, port)),
            Helper::AddressObject { address } => {
                Self::from_str(&address).map_err(serde::de::Error::custom)
            }
            Helper::Text(s) => Self::from_str(&s).map_err(serde::de::Error::custom),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsServer {
    target: DnsServerTarget,
    address: SocketAddr,
}

impl DnsServer {
    pub fn new(target: DnsServerTarget, hosts: Option<&HostsFileSource>) -> Result<Self> {
        let address = target.resolve(hosts)?;
        Ok(Self { target, address })
    }

    pub async fn new_async(
        target: DnsServerTarget,
        hosts: Option<&HostsFileSource>,
    ) -> Result<Self> {
        let address = target.resolve_async(hosts).await?;
        Ok(Self { target, address })
    }

    pub fn from_ip(address: SocketAddr) -> Self {
        Self {
            target: DnsServerTarget::Ip(address),
            address,
        }
    }

    pub fn from_target_and_addr(target: DnsServerTarget, address: SocketAddr) -> Self {
        Self { target, address }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn target(&self) -> &DnsServerTarget {
        &self.target
    }

    pub async fn connect_udp(&self) -> Result<tokio::net::UdpSocket> {
        let bind_addr: SocketAddr = if self.address.is_ipv6() {
            SocketAddr::from(([0u16; 8], 0))
        } else {
            SocketAddr::from(([0u8; 4], 0))
        };

        let socket = tokio::net::UdpSocket::bind(bind_addr).await.map_err(|e| {
            DiscoveryError::ServerUnreachable {
                address: self.address,
                reason: format!("failed to bind local UDP socket: {e}"),
            }
        })?;

        socket
            .connect(self.address)
            .await
            .map_err(|e| DiscoveryError::ServerUnreachable {
                address: self.address,
                reason: format!("failed to connect to DNS server: {e}"),
            })?;

        Ok(socket)
    }
}

#[derive(Debug, Clone, Default)]
pub struct StaticServerProvider {
    servers: Vec<DnsServer>,
    cached_addrs: Vec<SocketAddr>,
}

impl StaticServerProvider {
    pub fn new(servers: Vec<DnsServer>) -> Self {
        let cached_addrs = servers.iter().map(|s| s.address()).collect();
        Self {
            servers,
            cached_addrs,
        }
    }

    pub fn from_addresses(addrs: Vec<SocketAddr>) -> Self {
        let servers = addrs.into_iter().map(DnsServer::from_ip).collect();
        Self::new(servers)
    }

    pub fn from_targets(
        targets: &[DnsServerTarget],
        hosts: Option<&HostsFileSource>,
    ) -> Result<Self> {
        let mut servers = Vec::with_capacity(targets.len());
        for target in targets {
            let server = DnsServer::new(target.clone(), hosts)?;
            servers.push(server);
        }
        Ok(Self::new(servers))
    }

    pub async fn from_targets_async(
        targets: &[DnsServerTarget],
        hosts: Option<&HostsFileSource>,
    ) -> Result<Self> {
        let mut servers = Vec::with_capacity(targets.len());
        for target in targets {
            let server = DnsServer::new_async(target.clone(), hosts).await?;
            servers.push(server);
        }
        Ok(Self::new(servers))
    }

    pub fn servers_list(&self) -> &[DnsServer] {
        &self.servers
    }
}

impl DnsServerProvider for StaticServerProvider {
    fn servers(&self) -> &[SocketAddr] {
        &self.cached_addrs
    }
}

impl DnsServerProvider for Vec<SocketAddr> {
    fn servers(&self) -> &[SocketAddr] {
        self.as_slice()
    }
}

impl DnsServerProvider for [SocketAddr] {
    fn servers(&self) -> &[SocketAddr] {
        self
    }
}

impl DnsServerProvider for DnsServer {
    fn servers(&self) -> &[SocketAddr] {
        std::slice::from_ref(&self.address)
    }
}

impl<P: DnsServerProvider + ?Sized> DnsServerProvider for std::sync::Arc<P> {
    fn servers(&self) -> &[SocketAddr] {
        (**self).servers()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_resolve() {
        let ip_addr: SocketAddr = "10.96.0.10:53".parse().unwrap();
        assert_eq!(
            DnsServerTarget::from_ip(ip_addr).resolve(None).unwrap(),
            ip_addr
        );

        let hosts = HostsFileSource::from_content("192.168.10.5 coredns.internal\n");
        let resolved = DnsServerTarget::from_host_port("coredns.internal", 5353)
            .resolve(Some(&hosts))
            .unwrap();
        assert_eq!(resolved, "192.168.10.5:5353".parse().unwrap());

        let literal = DnsServerTarget::from_host_port("172.16.0.2", 53)
            .resolve(None)
            .unwrap();
        assert_eq!(literal, "172.16.0.2:53".parse().unwrap());
    }

    #[test]
    fn target_from_str() {
        let target1: DnsServerTarget = "10.0.0.1:53".parse().unwrap();
        assert_eq!(target1, DnsServerTarget::Ip("10.0.0.1:53".parse().unwrap()));

        let no_port_ip = "10.0.0.1".parse::<DnsServerTarget>();
        assert!(no_port_ip.is_err());

        let no_port_domain = "dns.local".parse::<DnsServerTarget>();
        assert!(no_port_domain.is_err());

        let target3: DnsServerTarget = "dns.local:5353".parse().unwrap();
        assert_eq!(
            target3,
            DnsServerTarget::Host {
                host: "dns.local".to_string(),
                port: 5353,
            }
        );
    }

    #[test]
    fn target_serde() {
        let json_obj = r#"{"host": "coredns.internal", "port": 53}"#;
        let target: DnsServerTarget = serde_json::from_str(json_obj).unwrap();
        assert_eq!(
            target,
            DnsServerTarget::Host {
                host: "coredns.internal".to_string(),
                port: 53,
            }
        );

        let json_str = r#""10.96.0.10:53""#;
        let target_ip: DnsServerTarget = serde_json::from_str(json_str).unwrap();
        assert_eq!(
            target_ip,
            DnsServerTarget::Ip("10.96.0.10:53".parse().unwrap())
        );
    }

    #[test]
    fn static_server_provider() {
        let hosts = HostsFileSource::from_content("10.0.1.1 dns1.local\n10.0.1.2 dns2.local");
        let targets = vec![
            DnsServerTarget::from_ip("127.0.0.1:53".parse().unwrap()),
            DnsServerTarget::from_host_port("dns1.local", 53),
        ];

        let provider = StaticServerProvider::from_targets(&targets, Some(&hosts)).unwrap();
        let servers = provider.servers();
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0], "127.0.0.1:53".parse().unwrap());
        assert_eq!(servers[1], "10.0.1.1:53".parse().unwrap());
    }

    #[tokio::test]
    async fn connect_udp() {
        let dummy = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dummy_addr = dummy.local_addr().unwrap();

        let server = DnsServer::from_ip(dummy_addr);
        let connected_socket = server.connect_udp().await.unwrap();

        assert_eq!(connected_socket.peer_addr().unwrap(), dummy_addr);
    }
}
