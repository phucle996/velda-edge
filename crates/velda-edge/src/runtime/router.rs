use velda_router::{
    GrpcRoute, Http1Route, Http2Route, Http3Route, Router, RouterBuilder, TcpRoute, UdpRoute,
};
use velda_sync::domain::listener::ListenerConfig;
use velda_sync::domain::route::RouteConfig;
use velda_sync::domain::upstream::UpstreamConfig;

use crate::error::EdgeError;

pub fn build_router(
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    listeners: &[ListenerConfig],
) -> Result<Router, EdgeError> {
    let mut builder = RouterBuilder::new();

    for (idx, route) in routes.iter().enumerate() {
        if !route.etp.is_empty() {
            continue;
        }
        let route_id = idx as u16;
        let listener_id = route.listener_id();
        let up_idx = upstreams
            .iter()
            .position(|u| u.id == route.upstream)
            .unwrap_or(0);
        let upstream_id = up_idx as u16;

        if route.kind.eq_ignore_ascii_case("l4") {
            let protocol_str = route.match_rule.protocol.as_deref().unwrap_or("tcp");

            if let Some(up) = upstreams.iter().find(|u| u.id == route.upstream) {
                let up_family = velda_core::ProtocolFamily::parse(&up.protocol.application)
                    .or_else(|| velda_core::ProtocolFamily::parse(&up.protocol.transport));
                if up_family != Some(velda_core::ProtocolFamily::Raw) {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "Cross-protocol violation: L4 {} route '{}' targets upstream '{}' with incompatible protocol '{}/{}'",
                            protocol_str,
                            route.id,
                            up.id,
                            up.protocol.application,
                            up.protocol.transport
                        ),
                    });
                }
            }

            match protocol_str.to_ascii_lowercase().as_str() {
                "tcp" => {
                    if route.session_affinity.is_some() {
                        return Err(EdgeError::InvalidConfig {
                            detail: format!(
                                "route '{}': session_affinity is strictly for L4 UDP routes and cannot be applied to TCP",
                                route.id
                            ),
                        });
                    }
                    let tcp_route = TcpRoute::new(route_id, listener_id, upstream_id);

                    builder = builder.add_tcp_route(tcp_route);
                }
                "udp" => {
                    let udp_idle_timeout = if route.timeouts.downstream_idle_ms == Some(0) {
                        None
                    } else {
                        let ms = route.timeouts.downstream_idle_ms.unwrap_or(30_000);
                        Some(std::time::Duration::from_millis(ms))
                    };

                    let session_affinity = match &route.session_affinity {
                        Some(aff) if aff.is_token() => {
                            velda_router::UdpSessionAffinity::PayloadToken {
                                offset: aff.offset,
                                len: aff.len,
                            }
                        }
                        _ => velda_router::UdpSessionAffinity::ClientAddr,
                    };

                    let udp_route = UdpRoute::new(route_id, listener_id, upstream_id)
                        .with_udp_idle_timeout(udp_idle_timeout)
                        .with_session_affinity(session_affinity);

                    builder = builder.add_udp_route(udp_route);
                }
                other => {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "route '{}': unsupported L4 transport protocol '{}'",
                            route.id, other
                        ),
                    });
                }
            }
        } else if route.kind.eq_ignore_ascii_case("l7") {
            if route.session_affinity.is_some() {
                return Err(EdgeError::InvalidConfig {
                    detail: format!(
                        "route '{}': session_affinity is strictly for L4 UDP routes and cannot be applied to L7",
                        route.id
                    ),
                });
            }

            let protocol_str = match route.match_rule.protocol.as_deref() {
                Some("grpc") => "grpc",
                Some("grpc_h3") => "grpc_h3",
                Some("http1") => "http1",
                Some("http2") => "http2",
                Some("http3") => "http3",
                Some("http") | None => {
                    let listener = listeners
                        .iter()
                        .find(|l| l.id == route.listener)
                        .ok_or_else(|| EdgeError::InvalidConfig {
                            detail: format!(
                                "route '{}': refers to unknown listener '{}'",
                                route.id, route.listener
                            ),
                        })?;
                    match listener.application.protocol.to_ascii_lowercase().as_str() {
                        "http3" => "http3",
                        "http" => "http",
                        "http1" => "http1",
                        "http2" => "http2",
                        "grpc" => "grpc",
                        "grpc_h3" => "grpc_h3",
                        other => {
                            return Err(EdgeError::InvalidConfig {
                                detail: format!(
                                    "route '{}': listener '{}' has non-L7 protocol '{}'",
                                    route.id, route.listener, other
                                ),
                            });
                        }
                    }
                }
                Some(other) => {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!("route '{}': unsupported protocol '{}'", route.id, other),
                    });
                }
            };

            if !route.container.is_empty() {
                if matches!(protocol_str, "grpc" | "grpc_h3") {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "Cross-protocol violation: gRPC route '{}' cannot target HTTP container '{}'",
                            route.id, route.container
                        ),
                    });
                }
            } else if let Some(up) = upstreams.iter().find(|u| u.id == route.upstream) {
                let route_family = velda_core::ProtocolFamily::parse(protocol_str);
                let up_family = match (
                    up.protocol.application.as_str(),
                    up.protocol.transport.as_str(),
                ) {
                    ("grpc", "udp" | "quic") => Some(velda_core::ProtocolFamily::GrpcUdp),
                    (app, _) => velda_core::ProtocolFamily::parse(app),
                };
                let compatible = route_family == up_family
                    || matches!(
                        (route_family, up_family),
                        (
                            Some(
                                velda_core::ProtocolFamily::GrpcTcp
                                    | velda_core::ProtocolFamily::GrpcUdp
                            ),
                            Some(
                                velda_core::ProtocolFamily::GrpcTcp
                                    | velda_core::ProtocolFamily::GrpcUdp
                            ),
                        )
                    );
                if !compatible {
                    return Err(EdgeError::InvalidConfig {
                        detail: format!(
                            "Cross-protocol violation: L7 {:?} route '{}' targets upstream '{}' with incompatible protocol family {:?}",
                            route_family, route.id, up.id, up_family
                        ),
                    });
                }
            }

            match protocol_str {
                "http" => {
                    let (mut http1_route, mut http2_route) =
                        if let Some(ref exact) = route.match_rule.path {
                            (
                                Http1Route::new_exact(route_id, listener_id, exact.clone()),
                                Http2Route::new_exact(route_id, listener_id, exact.clone()),
                            )
                        } else if let Some(ref prefix) = route.match_rule.path_prefix {
                            (
                                Http1Route::new(route_id, listener_id, prefix.clone()),
                                Http2Route::new(route_id, listener_id, prefix.clone()),
                            )
                        } else {
                            (
                                Http1Route::new(route_id, listener_id, "/"),
                                Http2Route::new(route_id, listener_id, "/"),
                            )
                        };

                    if let Some(ref host) = route.match_rule.host {
                        http1_route = http1_route.with_host(host.clone());
                        http2_route = http2_route.with_host(host.clone());
                    }

                    builder = builder
                        .add_http1_route(http1_route)
                        .add_http2_route(http2_route);
                }
                "grpc" | "grpc_h3" => {
                    let raw_service = route
                        .match_rule
                        .path
                        .as_deref()
                        .or(route.match_rule.path_prefix.as_deref())
                        .unwrap_or("*");
                    let clean = raw_service.strip_prefix('/').unwrap_or(raw_service);
                    let service = clean.strip_suffix('/').unwrap_or(clean);

                    let mut grpc_route = GrpcRoute::new(route_id, listener_id, service);

                    if let Some(ref auth) = route.match_rule.host {
                        grpc_route = grpc_route.with_authority(auth.clone());
                    }

                    builder = builder.add_grpc_route(grpc_route);
                }
                "http1" => {
                    let mut http1_route = if let Some(ref exact) = route.match_rule.path {
                        Http1Route::new_exact(route_id, listener_id, exact.clone())
                    } else if let Some(ref prefix) = route.match_rule.path_prefix {
                        Http1Route::new(route_id, listener_id, prefix.clone())
                    } else {
                        Http1Route::new(route_id, listener_id, "/")
                    };

                    if let Some(ref host) = route.match_rule.host {
                        http1_route = http1_route.with_host(host.clone());
                    }

                    builder = builder.add_http1_route(http1_route);
                }
                "http2" => {
                    let mut http2_route = if let Some(ref exact) = route.match_rule.path {
                        Http2Route::new_exact(route_id, listener_id, exact.clone())
                    } else if let Some(ref prefix) = route.match_rule.path_prefix {
                        Http2Route::new(route_id, listener_id, prefix.clone())
                    } else {
                        Http2Route::new(route_id, listener_id, "/")
                    };

                    if let Some(ref host) = route.match_rule.host {
                        http2_route = http2_route.with_host(host.clone());
                    }

                    builder = builder.add_http2_route(http2_route);
                }
                "http3" => {
                    let mut http3_route = if let Some(ref exact) = route.match_rule.path {
                        Http3Route::new_exact(route_id, listener_id, exact.clone())
                    } else if let Some(ref prefix) = route.match_rule.path_prefix {
                        Http3Route::new(route_id, listener_id, prefix.clone())
                    } else {
                        Http3Route::new(route_id, listener_id, "/")
                    };

                    if let Some(ref host) = route.match_rule.host {
                        http3_route = http3_route.with_host(host.clone());
                    }

                    builder = builder.add_http3_route(http3_route);
                }
                _ => unreachable!(),
            }
        }
    }

    builder.build().map_err(|e| EdgeError::InvalidConfig {
        detail: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_sync::domain::listener::{
        ListenerApplicationConfig, ListenerConfig, ListenerTlsConfig,
    };
    use velda_sync::domain::route::{RouteMatch, RouteTimeouts};
    use velda_sync::domain::upstream::{
        EndpointConfig, LoadBalancerConfig, UpstreamProtocolConfig, UpstreamTimeouts,
    };

    fn test_listener(id: &str, proto: &str, tls: bool) -> ListenerConfig {
        ListenerConfig {
            id: id.into(),
            address: "127.0.0.1:8080".into(),
            application: ListenerApplicationConfig {
                protocol: proto.into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: ListenerTlsConfig { enabled: tls },
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            raw: None,
            ai: None,
            telemetry_sampling: None,
            xdp: None,
        }
    }

    fn test_upstream(id: &str, transport: &str, app: &str, addr: &str) -> UpstreamConfig {
        UpstreamConfig {
            id: id.into(),
            mode: "endpoints".into(),
            protocol: UpstreamProtocolConfig {
                transport: transport.into(),
                application: app.into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: addr.into(),
                weight: 100,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
            },
            timeouts: UpstreamTimeouts {
                connect_ms: 500,
                idle_ms: 10_000,
                request_ms: None,
            },
            health_check: None,
            tls: None,
            pool: None,
            buffer: None,
        }
    }

    #[test]
    fn build_router_routes() {
        let listeners = vec![
            test_listener("postgres-in", "tcp", false),
            test_listener("dns-in", "udp", false),
            test_listener("http-in", "http1", false),
            test_listener("h3-in", "http3", true),
        ];

        let routes = vec![
            RouteConfig {
                id: "postgres-route".into(),
                kind: "l4".into(),
                listener: "postgres-in".into(),
                match_rule: RouteMatch {
                    protocol: Some("tcp".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "postgres-backend".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                phase_plugins: Default::default(),
            },
            RouteConfig {
                id: "dns-route".into(),
                kind: "l4".into(),
                listener: "dns-in".into(),
                match_rule: RouteMatch {
                    protocol: Some("udp".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "dns-backend".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                phase_plugins: Default::default(),
            },
            RouteConfig {
                id: "game-route".into(),
                kind: "l4".into(),
                listener: "game-in".into(),
                match_rule: RouteMatch {
                    protocol: Some("udp".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "dns-backend".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: Some(velda_sync::domain::route::SessionAffinityConfig::token(
                    0, 8,
                )),
                phase_plugins: Default::default(),
            },
            RouteConfig {
                id: "http-route".into(),
                kind: "l7".into(),
                listener: "http-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/api".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "http-backend".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                phase_plugins: Default::default(),
            },
            RouteConfig {
                id: "h3-route".into(),
                kind: "l7".into(),
                listener: "h3-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "http-backend".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                phase_plugins: Default::default(),
            },
        ];

        let upstreams = vec![
            test_upstream("postgres-backend", "tcp", "raw", "127.0.0.1:5432"),
            test_upstream("dns-backend", "udp", "raw", "127.0.0.1:53"),
            test_upstream("http-backend", "tcp", "http1", "127.0.0.1:8081"),
        ];

        let router = build_router(&routes, &upstreams, &listeners).unwrap();

        let tcp = router
            .route_tcp(velda_core::fnv1a_hash_32("postgres-in"))
            .unwrap();
        assert_eq!(tcp.upstream_id, 0);

        let udp = router
            .route_udp(velda_core::fnv1a_hash_32("dns-in"))
            .unwrap();
        assert_eq!(udp.upstream_id, 1);
        assert_eq!(
            udp.session_affinity,
            velda_router::UdpSessionAffinity::ClientAddr
        );

        let game_udp = router
            .route_udp(velda_core::fnv1a_hash_32("game-in"))
            .unwrap();
        assert_eq!(
            game_udp.session_affinity,
            velda_router::UdpSessionAffinity::PayloadToken { offset: 0, len: 8 }
        );

        let http_req = velda_router::Http1RouteRequest::new("/api/v1/users");
        assert_eq!(
            router
                .route_http1(velda_core::fnv1a_hash_32("http-in"), &http_req)
                .unwrap()
                .id,
            3
        );
        assert!(
            router
                .route_http2(
                    velda_core::fnv1a_hash_32("http-in"),
                    &velda_router::Http2RouteRequest::new("/api/v1/users"),
                )
                .is_none()
        );

        let h3_req = velda_router::Http3RouteRequest::new("/api/v1/health");
        assert_eq!(
            router
                .route_http3(velda_core::fnv1a_hash_32("h3-in"), &h3_req)
                .unwrap()
                .id,
            4
        );
        assert!(
            router
                .route_tcp(velda_core::fnv1a_hash_32("unknown"))
                .is_none()
        );
    }
}
