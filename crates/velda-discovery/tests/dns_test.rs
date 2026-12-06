use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use velda_discovery::{
    CacheLookup, DiscoveryError, DnsResolverConfig, DnsResolverProvider, Endpoint, HostsFileSource,
    ResolvConfServerProvider, StaticServerProvider, UdpDnsTransport,
};

struct TestUdpDnsServer {
    addr: SocketAddr,
    query_count: Arc<AtomicUsize>,
    active: Arc<AtomicBool>,
}

impl TestUdpDnsServer {
    async fn spawn(ip: Option<Ipv4Addr>, delay: Option<Duration>, is_nxdomain: bool) -> Self {
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let query_count = Arc::new(AtomicUsize::new(0));
        let count_clone = Arc::clone(&query_count);
        let active = Arc::new(AtomicBool::new(true));
        let active_clone = Arc::clone(&active);

        tokio::spawn(async move {
            let mut buf = [0u8; 512];
            while let Ok((len, peer)) = socket.recv_from(&mut buf).await {
                if !active_clone.load(Ordering::SeqCst) {
                    continue;
                }

                count_clone.fetch_add(1, Ordering::SeqCst);
                if let Some(d) = delay {
                    tokio::time::sleep(d).await;
                }

                let req_id = u16::from_be_bytes([buf[0], buf[1]]);
                let len = question_end(&buf, len);
                let qtype = u16::from_be_bytes([buf[len - 4], buf[len - 3]]);
                let mut resp = Vec::with_capacity(64);
                resp.extend_from_slice(&req_id.to_be_bytes());

                if is_nxdomain {
                    resp.extend_from_slice(&0x8183u16.to_be_bytes());
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&buf[12..len]);
                } else if qtype == 1 && ip.is_some() {
                    let addr = ip.unwrap();
                    resp.extend_from_slice(&0x8180u16.to_be_bytes());
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&buf[12..len]);

                    resp.extend_from_slice(&[0xC0, 0x0C]);
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&60u32.to_be_bytes());
                    resp.extend_from_slice(&4u16.to_be_bytes());
                    resp.extend_from_slice(&addr.octets());
                } else {
                    resp.extend_from_slice(&0x8180u16.to_be_bytes());
                    resp.extend_from_slice(&1u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&0u16.to_be_bytes());
                    resp.extend_from_slice(&buf[12..len]);
                }

                let _ = socket.send_to(&resp, peer).await;
            }
        });

        Self {
            addr,
            query_count,
            active,
        }
    }

    fn query_count(&self) -> usize {
        self.query_count.load(Ordering::SeqCst)
    }

    fn set_active(&self, is_active: bool) {
        self.active.store(is_active, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn hosts_bootstrap_cache() {
    let hosts_data = "192.168.10.50 myapp.internal\n";
    let hosts = HostsFileSource::from_content(hosts_data);
    let servers = ResolvConfServerProvider::with_servers(vec!["127.0.0.1:53".parse().unwrap()]);
    let transport = UdpDnsTransport::new();

    let resolver = Arc::new(DnsResolverProvider::with_hosts(servers, hosts, transport));

    assert_eq!(resolver.cache().get("myapp.internal"), CacheLookup::Miss);

    let endpoints = resolver.resolve("myapp.internal", 8080).await.unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0], Endpoint::from_v4([192, 168, 10, 50], 8080, 1));

    match resolver.cache().get("myapp.internal") {
        CacheLookup::Hit(ips) => {
            assert_eq!(&*ips, &["192.168.10.50".parse::<IpAddr>().unwrap()]);
        }
        other => panic!("Expected CacheLookup::Hit, got {other:?}"),
    }

    let endpoints2 = resolver.resolve("myapp.internal", 8080).await.unwrap();
    assert_eq!(
        endpoints2[0],
        Endpoint::from_v4([192, 168, 10, 50], 8080, 1)
    );
}

#[tokio::test]
async fn multi_server_failover() {
    let s1: SocketAddr = "127.0.0.1:1".parse().unwrap();
    let s2_server = TestUdpDnsServer::spawn(Some(Ipv4Addr::new(10, 0, 1, 1)), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![s1, s2_server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        query_timeout: Duration::from_millis(50),
        ..Default::default()
    };

    let resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
        servers, hosts, transport, config,
    ));
    let endpoints = resolver.resolve("api.prod.local", 443).await.unwrap();

    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0], Endpoint::from_v4([10, 0, 1, 1], 443, 1));
    assert!(s2_server.query_count() >= 1);
}

#[tokio::test]
async fn positive_cache_ttl() {
    let server = TestUdpDnsServer::spawn(Some(Ipv4Addr::new(10, 5, 5, 5)), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        positive_ttl: Duration::from_millis(50),
        hosts_ttl: Duration::from_millis(50),
        negative_ttl: Duration::from_millis(50),
        ..Default::default()
    };
    let resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
        servers, hosts, transport, config,
    ));

    let eps1 = resolver.resolve("cache.test", 80).await.unwrap();
    assert_eq!(eps1.len(), 1);
    let count1 = server.query_count();
    assert!(count1 >= 1);

    let eps2 = resolver.resolve("cache.test", 80).await.unwrap();
    assert_eq!(eps2.len(), 1);
    assert_eq!(server.query_count(), count1);

    tokio::time::sleep(Duration::from_millis(60)).await;

    let eps3 = resolver.resolve("cache.test", 80).await.unwrap();
    assert_eq!(eps3.len(), 1);
    assert!(server.query_count() > count1);
}

#[tokio::test]
async fn negative_cache_shield() {
    let server = TestUdpDnsServer::spawn(None, None, true).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        positive_ttl: Duration::from_secs(10),
        hosts_ttl: Duration::from_secs(10),
        negative_ttl: Duration::from_millis(100),
        ..Default::default()
    };
    let resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
        servers, hosts, transport, config,
    ));

    let res1 = resolver.resolve("nonexistent.local", 80).await;
    assert!(res1.is_err());
    let initial_count = server.query_count();

    let res2 = resolver.resolve("nonexistent.local", 80).await;
    match res2 {
        Err(DiscoveryError::NegativeCacheHit { .. }) => {}
        other => panic!("Expected NegativeCacheHit, got {other:?}"),
    }
    assert_eq!(server.query_count(), initial_count);
}

#[tokio::test]
async fn lkg_fallback() {
    let target_ip = Ipv4Addr::new(10, 20, 30, 40);
    let server = TestUdpDnsServer::spawn(Some(target_ip), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        positive_ttl: Duration::from_millis(15),
        hosts_ttl: Duration::from_millis(15),
        negative_ttl: Duration::from_millis(50),
        query_timeout: Duration::from_millis(10),
        ..Default::default()
    };

    let resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
        servers, hosts, transport, config,
    ));

    let eps = resolver.resolve("resilient.local", 8080).await.unwrap();
    assert_eq!(eps.len(), 1);
    assert_eq!(
        eps[0].ip,
        velda_core::lut::ip::v4_to_u128(u32::from_be_bytes(target_ip.octets()))
    );

    server.set_active(false);

    tokio::time::sleep(Duration::from_millis(25)).await;

    let fallback_eps = resolver.resolve("resilient.local", 8080).await.unwrap();
    assert_eq!(fallback_eps.len(), 1);
    assert_eq!(
        fallback_eps[0].ip,
        velda_core::lut::ip::v4_to_u128(u32::from_be_bytes(target_ip.octets()))
    );
}

#[tokio::test]
async fn case_insensitive_resolve() {
    let target_ip = Ipv4Addr::new(192, 168, 5, 5);
    let expected_ip = velda_core::lut::ip::v4_to_u128(u32::from_be_bytes(target_ip.octets()));
    let server = TestUdpDnsServer::spawn(Some(target_ip), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let resolver = Arc::new(DnsResolverProvider::with_hosts(servers, hosts, transport));

    let eps1 = resolver.resolve("api.case.test", 80).await.unwrap();
    assert_eq!(eps1[0].ip, expected_ip);

    let initial_queries = server.query_count();
    let eps2 = resolver.resolve("API.CASE.TEST", 80).await.unwrap();
    assert_eq!(eps2[0].ip, expected_ip);
    assert_eq!(
        server.query_count(),
        initial_queries,
        "Uppercase query must hit positive cache without additional wire queries"
    );

    let eps3 = resolver.resolve("Api.Case.Test", 80).await.unwrap();
    assert_eq!(eps3[0].ip, expected_ip);
    assert_eq!(
        server.query_count(),
        initial_queries,
        "MixedCase query must hit positive cache without additional wire queries"
    );
}

#[tokio::test]
async fn singleflight_coalesce() {
    let server = TestUdpDnsServer::spawn(
        Some(Ipv4Addr::new(10, 0, 0, 99)),
        Some(Duration::from_millis(15)),
        false,
    )
    .await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let resolver = Arc::new(DnsResolverProvider::with_hosts(servers, hosts, transport));

    let mut handles = Vec::new();
    for _ in 0..20 {
        let r = Arc::clone(&resolver);
        handles.push(tokio::spawn(async move {
            r.resolve("stampede.service", 8080).await
        }));
    }

    for handle in handles {
        let res = handle.await.unwrap().unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0], Endpoint::from_v4([10, 0, 0, 99], 8080, 1));
    }

    assert!(server.query_count() <= 2);
}

#[tokio::test]
async fn timeout_failover() {
    let s1_server = TestUdpDnsServer::spawn(
        Some(Ipv4Addr::new(10, 1, 1, 1)),
        Some(Duration::from_millis(200)),
        false,
    )
    .await;
    let s2_server = TestUdpDnsServer::spawn(Some(Ipv4Addr::new(10, 2, 2, 2)), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![s1_server.addr, s2_server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        query_timeout: Duration::from_millis(25),
        ..Default::default()
    };

    let resolver = DnsResolverProvider::with_hosts_and_config(servers, hosts, transport, config);

    let start = std::time::Instant::now();
    let eps = resolver.resolve("fast.service", 9090).await.unwrap();
    let elapsed = start.elapsed();

    assert_eq!(eps.len(), 1);
    assert_eq!(eps[0], Endpoint::from_v4([10, 2, 2, 2], 9090, 1));
    assert!(elapsed < Duration::from_millis(120));
}

#[tokio::test]
async fn resolve_ips_and_endpoints() {
    let target = Ipv4Addr::new(10, 1, 1, 1);
    let server = TestUdpDnsServer::spawn(Some(target), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let resolver = DnsResolverProvider::with_hosts(servers, hosts, transport);

    let ips = resolver.resolve_ips("api.service").await.unwrap();
    assert_eq!(&*ips, &[IpAddr::V4(target)]);

    let endpoints = resolver.resolve("api.service", 8080).await.unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0], Endpoint::from_v4(target.octets(), 8080, 1));
}

#[test]
fn config_for_topology() {
    let topo =
        velda_core::hardware::HardwareTopology::with_workers_and_memory(4, 8 * 1024 * 1024 * 1024);
    let cfg = DnsResolverConfig::for_topology(&topo);
    assert_eq!(
        cfg.cache_capacity,
        (topo.memory_bytes / (1024 * 1024)).clamp(256, 16384)
    );
    assert!(cfg.lkg_capacity <= cfg.cache_capacity);
}

#[tokio::test]
async fn bounded_lkg_eviction() {
    let target = Ipv4Addr::new(10, 99, 1, 1);
    let server = TestUdpDnsServer::spawn(Some(target), None, false).await;

    let servers = ResolvConfServerProvider::with_servers(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        lkg_capacity: 2,
        positive_ttl: Duration::from_millis(1),
        ..Default::default()
    };

    let resolver = DnsResolverProvider::with_hosts_and_config(servers, hosts, transport, config);

    let _ = resolver.resolve_ips("domain1.local").await.unwrap();
    let _ = resolver.resolve_ips("domain2.local").await.unwrap();
    let _ = resolver.resolve_ips("domain3.local").await.unwrap();

    server.set_active(false);
    tokio::time::sleep(Duration::from_millis(10)).await;

    let res3 = resolver.resolve_ips("domain3.local").await;
    assert!(res3.is_ok(), "Most recent domain must be retained in LKG");
}

#[tokio::test]
async fn nxdomain_no_lkg() {
    let server = TestUdpDnsServer::spawn(Some(Ipv4Addr::new(10, 0, 0, 99)), None, false).await;
    let servers = StaticServerProvider::from_addresses(vec![server.addr]);
    let hosts = HostsFileSource::empty();
    let transport = UdpDnsTransport::new();

    let config = DnsResolverConfig {
        positive_ttl: Duration::from_millis(5),
        query_timeout: Duration::from_millis(500),
        ..Default::default()
    };
    let resolver = DnsResolverProvider::with_hosts_and_config(servers, hosts, transport, config);

    let ips = resolver
        .resolve_ips("decommissioned.service")
        .await
        .unwrap();
    assert_eq!(ips, Arc::from([IpAddr::V4(Ipv4Addr::new(10, 0, 0, 99))]));

    tokio::time::sleep(Duration::from_millis(15)).await;

    server.set_active(false);
    let nx_server = TestUdpDnsServer::spawn(None, None, true).await;

    let dummy_server =
        TestUdpDnsServer::spawn(Some(Ipv4Addr::new(10, 0, 0, 99)), None, false).await;
    let fallback_resolver = DnsResolverProvider::with_hosts_and_config(
        StaticServerProvider::from_addresses(vec![dummy_server.addr, nx_server.addr]),
        HostsFileSource::empty(),
        UdpDnsTransport::new(),
        config,
    );
    let res_initial = fallback_resolver
        .resolve_ips("decommissioned.service")
        .await
        .unwrap();
    assert_eq!(
        res_initial,
        Arc::from([IpAddr::V4(Ipv4Addr::new(10, 0, 0, 99))])
    );

    tokio::time::sleep(Duration::from_millis(15)).await;
    dummy_server.set_active(false);

    let res = fallback_resolver
        .resolve_ips("decommissioned.service")
        .await;
    assert!(
        matches!(res, Err(DiscoveryError::NameNotFound { ref host, .. }) if host == "decommissioned.service"),
        "NXDOMAIN must fail with NameNotFound and refuse to serve stale LKG, got: {res:?}"
    );
}

#[tokio::test]
async fn hosts_dual_stack() {
    let hosts_content = "192.168.1.100 dual.internal\n2001:db8::1 dual.internal\n";
    let hosts = HostsFileSource::from_content(hosts_content);
    let resolver_with_hosts = DnsResolverProvider::with_hosts(
        StaticServerProvider::from_addresses(vec![]),
        hosts,
        UdpDnsTransport::new(),
    );

    let ips = resolver_with_hosts
        .resolve_ips("dual.internal")
        .await
        .unwrap();
    assert_eq!(
        ips.len(),
        2,
        "Both IPv4 and IPv6 must be loaded from hosts file"
    );
    assert!(ips.contains(&"192.168.1.100".parse().unwrap()));
    assert!(ips.contains(&"2001:db8::1".parse().unwrap()));
}

fn question_end(buf: &[u8], len: usize) -> usize {
    let mut p = 12;
    while p < len && buf[p] != 0 {
        p += 1 + buf[p] as usize;
    }
    (p + 5).min(len)
}
