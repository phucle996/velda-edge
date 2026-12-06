use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::broadcast;

use crate::dns::bootstrap::HostsFileSource;
use crate::dns::cache::{CacheLookup, DEFAULT_CACHE_CAPACITY, DnsCache};
use crate::dns::normalize_host;
use crate::dns::server::DnsServerProvider;
use crate::endpoint::Endpoint;
use crate::error::{DiscoveryError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsAnswer {
    pub ips: Vec<IpAddr>,
    pub ttl: Option<Duration>,
}

const MIN_POSITIVE_TTL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrvRecord {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrvAnswer {
    pub records: Vec<SrvRecord>,
    pub glue: Vec<(String, IpAddr)>,
    pub ttl: Option<Duration>,
}

pub trait DnsTransport: Send + Sync + 'static {
    fn query(
        &self,
        server: SocketAddr,
        host: &str,
    ) -> impl std::future::Future<Output = Result<DnsAnswer>> + Send;

    fn query_srv(
        &self,
        _server: SocketAddr,
        service: &str,
    ) -> impl std::future::Future<Output = Result<SrvAnswer>> + Send {
        let host = service.to_string();
        async move {
            Err(DiscoveryError::DnsResolutionFailed {
                host,
                reason: "SRV queries not supported by this transport".into(),
            })
        }
    }
}

impl<T: DnsTransport + ?Sized> DnsTransport for Arc<T> {
    fn query(
        &self,
        server: SocketAddr,
        host: &str,
    ) -> impl std::future::Future<Output = Result<DnsAnswer>> + Send {
        (**self).query(server, host)
    }

    fn query_srv(
        &self,
        server: SocketAddr,
        service: &str,
    ) -> impl std::future::Future<Output = Result<SrvAnswer>> + Send {
        (**self).query_srv(server, service)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DnsResolverConfig {
    pub positive_ttl: Duration,
    pub hosts_ttl: Duration,
    pub negative_ttl: Duration,
    pub query_timeout: Duration,
    pub cache_capacity: usize,
    pub lkg_capacity: usize,
    pub max_negative_ttl: Duration,
}

impl Default for DnsResolverConfig {
    fn default() -> Self {
        Self {
            positive_ttl: Duration::from_secs(30),
            hosts_ttl: Duration::from_secs(300),
            negative_ttl: Duration::from_secs(5),
            query_timeout: Duration::from_secs(2),
            cache_capacity: DEFAULT_CACHE_CAPACITY,
            lkg_capacity: 10_000,
            max_negative_ttl: Duration::from_secs(60),
        }
    }
}

impl DnsResolverConfig {
    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        let cache_capacity = (topo.memory_bytes / (1024 * 1024)).clamp(256, 16384);
        let lkg_capacity = (cache_capacity / 5).max(100);
        let query_timeout = if topo.available_cores >= 8 {
            Duration::from_millis(1500)
        } else {
            Duration::from_secs(2)
        };
        let negative_ttl = if topo.memory_bytes < 1024 * 1024 * 1024 {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(5)
        };

        Self {
            positive_ttl: Duration::from_secs(30),
            hosts_ttl: Duration::from_secs(300),
            negative_ttl,
            query_timeout,
            cache_capacity,
            lkg_capacity,
            max_negative_ttl: Duration::from_secs(60),
        }
    }
}

type InflightMap = HashMap<String, broadcast::Sender<Result<Arc<[IpAddr]>>>>;

pub struct DnsResolverProvider<S: DnsServerProvider, T: DnsTransport> {
    servers: S,
    hosts: HostsFileSource,
    transport: T,
    cache: DnsCache,
    config: DnsResolverConfig,
    lkg: RwLock<HashMap<String, Arc<[IpAddr]>>>,
    inflight: tokio::sync::Mutex<InflightMap>,
}

impl<S: DnsServerProvider, T: DnsTransport> DnsResolverProvider<S, T> {
    pub fn new(servers: S, transport: T) -> Self {
        let hosts = HostsFileSource::from_system().unwrap_or_default();
        Self::with_hosts_and_config(servers, hosts, transport, DnsResolverConfig::default())
    }

    pub fn with_hosts(servers: S, hosts: HostsFileSource, transport: T) -> Self {
        Self::with_hosts_and_config(servers, hosts, transport, DnsResolverConfig::default())
    }

    pub fn with_hosts_and_config(
        servers: S,
        hosts: HostsFileSource,
        transport: T,
        config: DnsResolverConfig,
    ) -> Self {
        let cache = DnsCache::with_capacity(config.cache_capacity);
        Self {
            servers,
            hosts,
            transport,
            cache,
            config,
            lkg: RwLock::new(HashMap::new()),
            inflight: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    pub fn cache(&self) -> &DnsCache {
        &self.cache
    }

    pub async fn resolve_ips(&self, host: &str) -> Result<Arc<[IpAddr]>> {
        match self.cache.get(host) {
            CacheLookup::Hit(ips) => {
                return Ok(ips);
            }
            CacheLookup::NegativeHit => {
                return Err(DiscoveryError::NegativeCacheHit {
                    host: host.to_string(),
                });
            }
            CacheLookup::Miss => {}
        }

        let key = normalize_host(host);

        if let Some(ips) = self.hosts.lookup(key.as_ref())
            && !ips.is_empty()
        {
            let ips_arc: Arc<[IpAddr]> = Arc::from(ips);
            self.cache.insert_positive_arc(
                key.as_ref(),
                Arc::clone(&ips_arc),
                self.config.hosts_ttl,
            );
            return Ok(ips_arc);
        }

        let mut inflight = self.inflight.lock().await;
        if let Some(tx) = inflight.get(key.as_ref()) {
            let mut rx = tx.subscribe();
            drop(inflight);
            return match rx.recv().await {
                Ok(result) => result,
                Err(_) => self.execute_wire_query(host, key.as_ref()).await,
            };
        }

        let owned_key = key.into_owned();
        let (tx, _) = broadcast::channel(1);
        inflight.insert(owned_key.clone(), tx);
        drop(inflight);

        let outcome = self.execute_wire_query(host, &owned_key).await;

        let mut inflight = self.inflight.lock().await;
        if let Some(tx) = inflight.remove(&owned_key) {
            let _ = tx.send(outcome.clone());
        }
        outcome
    }

    pub async fn resolve(&self, host: &str, port: u16) -> Result<Vec<Endpoint>> {
        let ips = self.resolve_ips(host).await?;
        Ok(ips_to_endpoints(port, &ips))
    }

    async fn execute_wire_query(&self, host: &str, key: &str) -> Result<Arc<[IpAddr]>> {
        let server_list = self.servers.servers();
        if server_list.is_empty() {
            return Err(DiscoveryError::EmptyServerList);
        }

        let mut last_err = None;
        let mut is_name_not_found = false;
        for &server in server_list {
            let query_future = self.transport.query(server, key);
            match tokio::time::timeout(self.config.query_timeout, query_future).await {
                Ok(Ok(answer)) if !answer.ips.is_empty() => {
                    let ttl = answer.ttl.map_or(self.config.positive_ttl, |t| {
                        t.max(MIN_POSITIVE_TTL).min(self.config.positive_ttl)
                    });
                    let ips: Arc<[IpAddr]> = Arc::from(answer.ips);

                    self.cache.insert_positive_arc(key, Arc::clone(&ips), ttl);

                    {
                        let mut lkg = self.lkg.write().unwrap();
                        if !lkg.contains_key(key)
                            && lkg.len() >= self.config.lkg_capacity
                            && let Some(first_key) = lkg.keys().next().cloned()
                        {
                            lkg.remove(&first_key);
                        }
                        lkg.insert(key.to_string(), Arc::clone(&ips));
                    }

                    return Ok(ips);
                }
                Ok(Ok(_)) => {
                    last_err = Some(DiscoveryError::DnsResolutionFailed {
                        host: host.to_string(),
                        reason: "no A/AAAA records returned".into(),
                    });
                }
                Ok(Err(DiscoveryError::NameNotFound {
                    host: err_host,
                    negative_ttl,
                })) => {
                    is_name_not_found = true;
                    last_err = Some(DiscoveryError::NameNotFound {
                        host: err_host,
                        negative_ttl,
                    });
                    break;
                }
                Ok(Err(err)) => {
                    last_err = Some(err);
                }
                Err(_) => {
                    tracing::warn!(
                        server = %server,
                        host = %host,
                        timeout_ms = self.config.query_timeout.as_millis(),
                        "DNS nameserver query timed out; failing over to next server"
                    );
                    last_err = Some(DiscoveryError::ServerUnreachable {
                        address: server,
                        reason: format!("query timed out after {:?}", self.config.query_timeout),
                    });
                }
            }
        }

        if !is_name_not_found && let Some(lkg_ips) = self.lkg.read().unwrap().get(key) {
            tracing::warn!(
                host = %host,
                "DNS lookup failed across all nameservers; falling back to Last-Known-Good (LKG) addresses"
            );
            self.cache
                .insert_positive_arc(key, Arc::clone(lkg_ips), self.config.negative_ttl);
            return Ok(Arc::clone(lkg_ips));
        }

        if is_name_not_found {
            let mut lkg = self.lkg.write().unwrap();
            lkg.remove(key);
        }

        let negative_ttl = match &last_err {
            Some(DiscoveryError::NameNotFound {
                negative_ttl: Some(t),
                ..
            }) => (*t)
                .max(self.config.negative_ttl)
                .min(self.config.max_negative_ttl),
            _ => self.config.negative_ttl,
        };
        self.cache.insert_negative(key, negative_ttl);

        Err(
            last_err.unwrap_or_else(|| DiscoveryError::DnsResolutionFailed {
                host: host.to_string(),
                reason: "all nameservers failed".into(),
            }),
        )
    }

    pub async fn resolve_srv(&self, service: &str) -> Result<Vec<Endpoint>> {
        let servers = self.servers.servers();
        if servers.is_empty() {
            return Err(DiscoveryError::DnsResolutionFailed {
                host: service.to_string(),
                reason: "no upstream DNS nameservers configured".into(),
            });
        }

        let mut last_err = None;
        let mut srv_answer = None;

        for &server_addr in servers {
            match tokio::time::timeout(
                self.config.query_timeout,
                self.transport.query_srv(server_addr, service),
            )
            .await
            {
                Ok(Ok(ans)) if !ans.records.is_empty() => {
                    srv_answer = Some(ans);
                    break;
                }
                Ok(Ok(_)) => {
                    last_err = Some(DiscoveryError::DnsResolutionFailed {
                        host: service.to_string(),
                        reason: "nameserver returned empty SRV record list".into(),
                    });
                }
                Ok(Err(e)) => {
                    last_err = Some(e);
                }
                Err(_) => {
                    last_err = Some(DiscoveryError::DnsResolutionFailed {
                        host: service.to_string(),
                        reason: format!(
                            "SRV query to {server_addr} timed out after {:?}",
                            self.config.query_timeout
                        ),
                    });
                }
            }
        }

        let Some(ans) = srv_answer else {
            return Err(
                last_err.unwrap_or_else(|| DiscoveryError::DnsResolutionFailed {
                    host: service.to_string(),
                    reason: "all nameservers failed SRV query".into(),
                }),
            );
        };

        let mut endpoints = Vec::new();
        for srv in ans.records {
            if srv.target.is_empty() || srv.target == "." {
                continue;
            }
            let weight = (srv.weight as u32).max(1);
            let mut matched_glue = false;
            for (name, ip) in &ans.glue {
                if name.eq_ignore_ascii_case(&srv.target) {
                    endpoints.push(ip_to_endpoint(*ip, srv.port, weight));
                    matched_glue = true;
                }
            }
            if !matched_glue && let Ok(target_eps) = self.resolve(&srv.target, srv.port).await {
                for ep in target_eps {
                    let mut weighted = ep;
                    weighted.weight = weight;
                    endpoints.push(weighted);
                }
            }
        }

        if endpoints.is_empty() {
            return Err(DiscoveryError::DnsResolutionFailed {
                host: service.to_string(),
                reason: "SRV records resolved to zero usable endpoints".into(),
            });
        }

        Ok(endpoints)
    }
}

#[inline]
fn ip_to_endpoint(ip: IpAddr, port: u16, weight: u32) -> Endpoint {
    match ip {
        IpAddr::V4(v4) => Endpoint::from_v4(v4.octets(), port, weight),
        IpAddr::V6(v6) => Endpoint::from_v6(v6.octets(), port, weight),
    }
}

fn ips_to_endpoints(port: u16, ips: &[IpAddr]) -> Vec<Endpoint> {
    ips.iter().map(|&ip| ip_to_endpoint(ip, port, 1)).collect()
}
