use std::net::SocketAddr;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use velda_core::Endpoint;
use velda_discovery::{
    Discovery, DnsResolverConfig, DnsResolverProvider, HostsFileSource, ResolvConfServerProvider,
    StaticServerProvider, UdpDnsTransport,
};
use velda_sync::domain::upstream::UpstreamConfig;
use velda_tls::TlsClientEngine;
use velda_upstream::{
    ActiveHealthConfig, HealthConfig, PassiveHealthConfig, Upstream, UpstreamTimeouts,
};

use super::grpc::{GrpcRdmaUpstream, GrpcTcpUpstream, GrpcUdpUpstream};
use super::http::{Http1Upstream, Http2Upstream, Http3Upstream};
use super::lb::LbAlgorithm;
use super::raw::{TcpUpstream, UdpUpstream};
use super::rdma::RdmaUpstream;
use super::table::{GrpcUpstream, HttpUpstream, RawUpstream, SubUpstreamTable, UpstreamTable};

pub fn build_upstreams(
    configs: &[UpstreamConfig],
    tls_client: Option<&TlsClientEngine>,
    dns_config: &DnsResolverConfig,
) -> UpstreamTable {
    let mut raw_map = FxHashMap::default();
    let mut http_map = FxHashMap::default();
    let mut grpc_map = FxHashMap::default();
    let mut rdma_map = FxHashMap::default();

    let shared_tls_client = tls_client.map(|c| Arc::new(c.clone()));

    let has_dns_upstreams = configs.iter().any(|c| {
        c.mode.eq_ignore_ascii_case("dns")
            || c.target
                .as_ref()
                .is_some_and(|t| t.host.parse::<std::net::IpAddr>().is_err())
    });

    let dns_env = if has_dns_upstreams {
        let system_hosts = HostsFileSource::load_system();
        let transport = UdpDnsTransport::new();
        let default_servers = ResolvConfServerProvider::load_system();
        let default_resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
            default_servers,
            system_hosts.clone(),
            transport,
            *dns_config,
        ));
        Some((system_hosts, transport, default_resolver))
    } else {
        None
    };

    for (idx, config) in configs.iter().enumerate() {
        let mut endpoints = Vec::new();
        for ep in &config.endpoints {
            if let Ok(addr) = ep.address.parse::<SocketAddr>() {
                let (ip, port_be) = velda_sock::socket_addr_to_raw(addr);
                endpoints.push(Endpoint::from_raw(ip, port_be, ep.weight));
            }
        }

        let is_dns_mode = config.mode.eq_ignore_ascii_case("dns");
        let mut dns_hostname_target: Option<(String, u16)> = None;

        if let Some(ref target) = config.target {
            if let Ok(ip) = target.host.parse::<std::net::IpAddr>() {
                if endpoints.is_empty() {
                    let ep = match ip {
                        std::net::IpAddr::V4(v4) => Endpoint::from_v4(v4.octets(), target.port, 1),
                        std::net::IpAddr::V6(v6) => Endpoint::from_v6(v6.octets(), target.port, 1),
                    };
                    endpoints.push(ep);
                }
            } else {
                dns_hostname_target = Some((target.host.clone(), target.port));
            }
        }

        let discovery = if let Some((ref system_hosts, transport, ref default_resolver)) = dns_env {
            if (is_dns_mode || dns_hostname_target.is_some())
                && let Some((host, port)) = dns_hostname_target
            {
                let refresh_interval = config
                    .resolver
                    .as_ref()
                    .and_then(|r| r.refresh_interval_ms)
                    .map(std::time::Duration::from_millis)
                    .unwrap_or(dns_config.positive_ttl);

                let custom_nameservers: Vec<SocketAddr> = config
                    .resolver
                    .as_ref()
                    .map(|r| {
                        r.nameservers
                            .iter()
                            .filter_map(|ns| {
                                if let Ok(sa) = ns.parse::<SocketAddr>() {
                                    Some(sa)
                                } else if let Ok(ip) = ns.parse::<std::net::IpAddr>() {
                                    Some(SocketAddr::new(ip, 53))
                                } else {
                                    None
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                if !custom_nameservers.is_empty() {
                    let server_provider = StaticServerProvider::from_addresses(custom_nameservers);
                    let resolver = Arc::new(DnsResolverProvider::with_hosts_and_config(
                        server_provider,
                        system_hosts.clone(),
                        transport,
                        *dns_config,
                    ));
                    Discovery::new_dns_with_initial(
                        host,
                        port,
                        refresh_interval,
                        resolver,
                        endpoints,
                    )
                } else {
                    let resolver = Arc::clone(default_resolver);
                    Discovery::new_dns_with_initial(
                        host,
                        port,
                        refresh_interval,
                        resolver,
                        endpoints,
                    )
                }
            } else {
                Discovery::new_explicit(endpoints)
            }
        } else {
            Discovery::new_explicit(endpoints)
        };

        let timeouts = UpstreamTimeouts {
            connect: std::time::Duration::from_millis(config.timeouts.connect_ms.max(2000)),
            idle: std::time::Duration::from_millis(config.timeouts.idle_ms),
            request: config
                .timeouts
                .request_ms
                .map(std::time::Duration::from_millis),
        };

        let target_sni: Option<Arc<str>> = config
            .tls
            .as_ref()
            .and_then(|t| t.sni.first())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(Arc::from);
        let is_tls = config.tls.is_some();
        let protocol_str = Arc::from(config.protocol.transport.as_str());
        let balancer = LbAlgorithm::from_name_with_capacity(
            &config.load_balancer.algorithm,
            config.endpoints.len(),
        );

        let topology = velda_core::hardware::global_hardware_topology();
        let default_shards = topology.concurrency_shards;
        let default_max_idle = velda_connection_pool::MAX_CONNS_PER_BUCKET;
        let default_max_streams = velda_connection_pool::MAX_STREAMS_PER_CONN;

        let pool_opt = config.pool.as_ref();
        let shard_count = pool_opt
            .and_then(|p| p.concurrency_shards)
            .map(|s| s.max(default_shards).next_power_of_two())
            .unwrap_or(default_shards);
        let max_idle = pool_opt
            .and_then(|p| p.max_idle_per_key)
            .unwrap_or(default_max_idle)
            .clamp(1, velda_connection_pool::MAX_CONNS_PER_BUCKET);
        let max_streams = pool_opt
            .and_then(|p| p.max_concurrent_streams)
            .unwrap_or(default_max_streams)
            .clamp(1, velda_connection_pool::MAX_STREAMS_PER_CONN);
        let mux_conns = pool_opt
            .and_then(|p| p.max_idle_per_key)
            .unwrap_or(velda_connection_pool::MAX_MUX_CONNS_PER_KEY)
            .clamp(1, velda_connection_pool::MAX_MUX_CONNS_PER_KEY);
        let idle_timeout = pool_opt
            .and_then(|p| p.idle_timeout_ms.map(std::time::Duration::from_millis))
            .unwrap_or(timeouts.idle);
        let max_lifetime = pool_opt
            .and_then(|p| p.max_lifetime_ms.map(std::time::Duration::from_millis))
            .or(Some(velda_connection_pool::DEFAULT_MAX_LIFETIME));

        let pool_config = velda_connection_pool::PoolConfig {
            max_idle_per_key: max_idle,
            max_concurrent_streams: max_streams,
            idle_timeout,
            max_lifetime,
        };

        let health_config = match &config.health_check {
            Some(hc) => HealthConfig {
                passive: hc.passive.as_ref().map(|p| PassiveHealthConfig {
                    enabled: p.enabled,
                    max_consecutive_failures: p.max_consecutive_failures,
                    cooldown: std::time::Duration::from_millis(p.cooldown_ms),
                }),
                active: hc.active.as_ref().map(|a| ActiveHealthConfig {
                    enabled: a.enabled,
                    interval: std::time::Duration::from_millis(a.interval_ms),
                    timeout: std::time::Duration::from_millis(a.timeout_ms),
                    unhealthy_threshold: a.unhealthy_threshold,
                    healthy_threshold: a.healthy_threshold,
                    check_type: a.check_type.clone(),
                    path: a.path.clone(),
                    expected_statuses: a.expected_statuses.clone(),
                }),
            },
            None => HealthConfig::default(),
        };

        let inner = Upstream::new(&config.id, protocol_str, discovery, balancer, timeouts)
            .with_health_config(health_config);

        let transport = config.protocol.transport.to_ascii_lowercase();
        let app = config.protocol.application.to_ascii_lowercase();

        let is_rdma = transport == "rdma";
        let is_quic =
            app == "http3" || (app == "grpc" && matches!(transport.as_str(), "quic" | "udp"));
        let expected_alpn = match app.as_str() {
            "http1" if !is_rdma => Some("http/1.1"),
            "http2" if !is_rdma => Some("h2"),
            "grpc" if !is_quic && !is_rdma => Some("h2"),
            "http3" => Some("h3"),
            _ => None,
        };
        let alpn_mismatch = match (config.tls.as_ref(), expected_alpn) {
            (Some(t), Some(expected)) => {
                !t.alpn.is_empty()
                    && !t
                        .alpn
                        .iter()
                        .any(|a| a.trim().eq_ignore_ascii_case(expected))
            }
            _ => false,
        };
        let needs_tls_identity = is_tls && (is_quic || expected_alpn.is_some());
        let tls_reject = if is_quic && target_sni.is_none() {
            Some("QUIC upstream requires tls.sni")
        } else if needs_tls_identity && target_sni.is_none() {
            Some("TLS upstream requires a non-empty tls.sni")
        } else if needs_tls_identity && !is_quic && shared_tls_client.is_none() {
            Some("TLS upstream declared but no TLS client engine compiled")
        } else if alpn_mismatch {
            Some("tls.alpn does not contain the protocol id spoken by this upstream")
        } else {
            None
        };
        if let Some(reason) = tls_reject {
            tracing::error!(upstream = %config.id, application = %app, reason, "Upstream rejected at compile time");
            continue;
        }

        let tls = match (is_tls, shared_tls_client.as_ref(), target_sni.clone()) {
            (true, Some(engine), Some(sni)) => {
                let upstream_engine = if let Some(tls_cfg) = &config.tls {
                    let client_cfg = velda_tls::ClientTlsConfig {
                        sni: tls_cfg.sni.clone(),
                        versions: tls_cfg.versions.clone(),
                        alpn: tls_cfg.alpn.clone(),
                        ca_pem: tls_cfg.ca_pem.clone(),
                        client_cert_pem: tls_cfg.client_cert_pem.clone(),
                        client_key_pem: tls_cfg.client_key_pem.clone(),
                        insecure_skip_verify: tls_cfg.insecure_skip_verify,
                    };
                    velda_tls::TlsClientEngine::new(&[client_cfg])
                        .map(Arc::new)
                        .unwrap_or_else(|_| Arc::clone(engine))
                } else {
                    Arc::clone(engine)
                };
                Some((upstream_engine, sni))
            }
            _ => None,
        };

        let uid = idx as u16;

        match app.as_str() {
            "grpc" => {
                if is_rdma {
                    let mut rdma_config =
                        velda_rdma::RdmaConfig::for_streaming(config.protocol.streaming, None);
                    rdma_config.timeout_ms = timeouts.connect.as_millis().max(1000) as u64;
                    grpc_map.insert(
                        uid,
                        Arc::new(GrpcUpstream::Rdma(Arc::new(GrpcRdmaUpstream::new(
                            inner,
                            rdma_config,
                            config.protocol.streaming,
                            shard_count,
                            max_streams,
                        )))),
                    );
                } else if matches!(transport.as_str(), "quic" | "udp") {
                    let Some(sni) = target_sni else { continue };
                    let quic_client_config = match compile_quic_config(
                        config,
                        &sni,
                        &["grpc-exp", "h3"],
                    ) {
                        Ok(cfg) => cfg,
                        Err(e) => {
                            tracing::error!(
                                upstream = %config.id,
                                application = %app,
                                error = %e,
                                "Upstream rejected: Failed to compile QUIC TLS client configuration"
                            );
                            continue;
                        }
                    };
                    grpc_map.insert(
                        uid,
                        Arc::new(GrpcUpstream::Udp(Arc::new(GrpcUdpUpstream::new(
                            inner,
                            sni,
                            config.protocol.streaming,
                            shard_count,
                            max_streams,
                            quic_client_config,
                        )))),
                    );
                } else {
                    grpc_map.insert(
                        uid,
                        Arc::new(GrpcUpstream::Tcp(Arc::new(GrpcTcpUpstream::new(
                            inner,
                            tls,
                            config.protocol.streaming,
                            shard_count,
                            max_streams,
                        )))),
                    );
                }
            }
            "http3" => {
                let Some(sni) = target_sni else { continue };
                let quic_client_config = match compile_quic_config(config, &sni, &["h3"]) {
                    Ok(cfg) => cfg,
                    Err(e) => {
                        tracing::error!(
                            upstream = %config.id,
                            application = %app,
                            error = %e,
                            "Upstream rejected: Failed to compile QUIC TLS client configuration"
                        );
                        continue;
                    }
                };
                http_map.insert(
                    uid,
                    Arc::new(HttpUpstream::Http3(Arc::new(Http3Upstream::new(
                        inner,
                        sni,
                        config.protocol.streaming,
                        shard_count,
                        mux_conns,
                        max_streams.min(512),
                        quic_client_config,
                    )))),
                );
            }
            "http2" => {
                let (h2_tls, h2_rdma) = if is_rdma {
                    let mut rdma_config =
                        velda_rdma::RdmaConfig::for_streaming(config.protocol.streaming, None);
                    rdma_config.timeout_ms = timeouts.connect.as_millis().max(1000) as u64;
                    (None, Some(rdma_config))
                } else {
                    (tls, None)
                };
                http_map.insert(
                    uid,
                    Arc::new(HttpUpstream::Http2(Arc::new(Http2Upstream::new(
                        inner,
                        h2_tls,
                        h2_rdma,
                        config.protocol.streaming,
                        shard_count,
                        mux_conns,
                        max_streams,
                    )))),
                );
            }
            "http" | "http1" => {
                let (h1_tls, h1_rdma) = if is_rdma {
                    let mut rdma_config =
                        velda_rdma::RdmaConfig::for_streaming(config.protocol.streaming, None);
                    rdma_config.timeout_ms = timeouts.connect.as_millis().max(1000) as u64;
                    (None, Some(rdma_config))
                } else {
                    (tls, None)
                };
                http_map.insert(
                    uid,
                    Arc::new(HttpUpstream::Http1(Arc::new(Http1Upstream::new(
                        inner,
                        h1_tls,
                        h1_rdma,
                        config.protocol.streaming,
                        pool_config,
                        shard_count,
                        config.buffer.as_ref(),
                    )))),
                );
            }
            "raw" | "tcp" | "rdma" if is_rdma => {
                let rdma_config = velda_rdma::RdmaConfig {
                    device_name: None,
                    timeout_ms: timeouts.connect.as_millis().max(1000) as u64,
                    ..Default::default()
                };
                let u = Arc::new(RdmaUpstream::new(inner, rdma_config, pool_config));
                rdma_map.insert(uid, Arc::clone(&u));
                raw_map.insert(uid, Arc::new(RawUpstream::Rdma(u)));
            }
            "raw" | "udp" if transport == "udp" => {
                raw_map.insert(
                    uid,
                    Arc::new(RawUpstream::Udp(Arc::new(UdpUpstream::new(inner)))),
                );
            }
            "raw" | "tcp" => {
                raw_map.insert(
                    uid,
                    Arc::new(RawUpstream::Tcp(Arc::new(TcpUpstream::new(inner)))),
                );
            }
            other => {
                tracing::warn!(
                    upstream = %config.id,
                    application = %other,
                    "Unknown or unsupported upstream protocol; skipped"
                );
            }
        }
    }

    UpstreamTable {
        raw: Arc::new(SubUpstreamTable::new(raw_map)),
        http: Arc::new(SubUpstreamTable::new(http_map)),
        grpc: Arc::new(SubUpstreamTable::new(grpc_map)),
        rdma: Arc::new(SubUpstreamTable::new(rdma_map)),
    }
}

pub fn build_upstreams_default(
    configs: &[UpstreamConfig],
    tls_client: Option<&TlsClientEngine>,
) -> UpstreamTable {
    let topo = velda_core::hardware::global_hardware_topology();
    let dns_config = DnsResolverConfig::for_topology(topo);
    build_upstreams(configs, tls_client, &dns_config)
}

fn compile_quic_config(
    config: &UpstreamConfig,
    sni: &str,
    default_alpn: &[&str],
) -> Result<Arc<velda_http3::quinn_proto::ClientConfig>, velda_tls::TlsError> {
    let client_cfg = if let Some(tls_cfg) = &config.tls {
        velda_tls::ClientTlsConfig {
            sni: tls_cfg.sni.clone(),
            versions: if tls_cfg.versions.is_empty() {
                vec!["tls1.3".into()]
            } else {
                tls_cfg.versions.clone()
            },
            alpn: if tls_cfg.alpn.is_empty() {
                default_alpn.iter().map(|s| s.to_string()).collect()
            } else {
                tls_cfg.alpn.clone()
            },
            ca_pem: tls_cfg.ca_pem.clone(),
            client_cert_pem: tls_cfg.client_cert_pem.clone(),
            client_key_pem: tls_cfg.client_key_pem.clone(),
            insecure_skip_verify: tls_cfg.insecure_skip_verify,
        }
    } else {
        velda_tls::ClientTlsConfig {
            sni: vec![sni.to_string()],
            versions: vec!["tls1.3".into()],
            alpn: default_alpn.iter().map(|s| s.to_string()).collect(),
            ca_pem: None,
            client_cert_pem: None,
            client_key_pem: None,
            insecure_skip_verify: false,
        }
    };
    client_cfg
        .build()
        .and_then(velda_tls::client::build_quic_client_config)
        .map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_sync::domain::upstream::{
        DnsTarget, EndpointConfig, LoadBalancerConfig, ResolverConfig, UpstreamProtocolConfig,
        UpstreamTimeouts as SyncTimeouts,
    };

    fn make_test_upstream(id: &str, app: &str, mode: &str) -> UpstreamConfig {
        UpstreamConfig {
            id: id.to_string(),
            mode: mode.to_string(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".to_string(),
                application: app.to_string(),
                streaming: velda_core::StreamingMode::disabled(),
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: "127.0.0.1:8080".to_string(),
                weight: 1,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".to_string(),
            },
            timeouts: SyncTimeouts {
                connect_ms: 1000,
                idle_ms: 5000,
                request_ms: Some(3000),
            },
            health_check: None,
            tls: None,
            pool: None,
            buffer: None,
        }
    }

    fn test_tls(sni: &[&str]) -> Option<velda_sync::domain::upstream::UpstreamTlsConfig> {
        Some(velda_sync::domain::upstream::UpstreamTlsConfig {
            ca_pem: None,
            client_cert_pem: None,
            client_key_pem: None,
            versions: vec!["tls1.3".into()],
            alpn: vec![],
            sni: sni.iter().map(|s| s.to_string()).collect(),
            insecure_skip_verify: false,
        })
    }

    #[test]
    fn build_protocols() {
        assert!(build_upstreams_default(&[], None).is_empty());

        let mut u_dns = make_test_upstream("u-dns", "http1", "dns");
        u_dns.target = Some(DnsTarget {
            host: "backend.local".to_string(),
            port: 8080,
        });
        u_dns.resolver = Some(ResolverConfig {
            mode: None,
            nameservers: vec!["1.1.1.1:53".to_string()],
            refresh_interval_ms: Some(1000),
        });

        let configs = vec![
            make_test_upstream("u-http1", "http1", "static"),
            make_test_upstream("u-http2", "http2", "static"),
            make_test_upstream("u-tcp", "raw", "static"),
            {
                let mut u = make_test_upstream("u-udp", "raw", "static");
                u.protocol.transport = "udp".to_string();
                u
            },
            make_test_upstream("u-grpc-tcp", "grpc", "static"),
            {
                let mut u = make_test_upstream("u-grpc-udp", "grpc", "static");
                u.protocol.transport = "udp".to_string();
                u.tls = test_tls(&["example.com"]);
                u
            },
            {
                let mut u = make_test_upstream("u-http3", "http3", "static");
                u.protocol.transport = "udp".to_string();
                u.tls = test_tls(&["example.com"]);
                u
            },
            {
                let mut u = make_test_upstream("u-rdma", "raw", "static");
                u.protocol.transport = "rdma".to_string();
                u
            },
            {
                let mut u = make_test_upstream("u-http1-rdma", "http1", "static");
                u.protocol.transport = "rdma".to_string();
                u
            },
            {
                let mut u = make_test_upstream("u-http2-rdma", "http2", "static");
                u.protocol.transport = "rdma".to_string();
                u
            },
            u_dns,
        ];

        let table = build_upstreams_default(&configs, None);
        assert_eq!(table.raw.len(), 3);
        assert_eq!(table.http.len(), 6);
        assert_eq!(table.grpc.len(), 2);
        assert_eq!(table.rdma.len(), 1);
        assert_eq!(table.len(), 12);
        assert_eq!(table.get_http(10).unwrap().id(), "u-dns");
    }

    #[test]
    fn reject_invalid_tls() {
        let mut no_sni_quic = make_test_upstream("u-h3-bad", "http3", "static");
        no_sni_quic.tls = test_tls(&[]);

        let mut tls_no_engine = make_test_upstream("u-h1-tls", "http1", "static");
        tls_no_engine.tls = test_tls(&["example.com"]);

        let table = build_upstreams_default(&[no_sni_quic, tls_no_engine], None);
        assert!(table.is_empty());
    }
}
