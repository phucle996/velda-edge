use velda_sync::domain::container::ContainerSyncConfig;
use velda_sync::domain::etp::EtpSyncConfig;
use velda_sync::domain::route::RouteConfig;
use velda_sync::domain::upstream::UpstreamConfig;

pub fn prepare_runtime_luts(
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    containers: &[ContainerSyncConfig],
    etps: &[EtpSyncConfig],
) -> (
    Box<[u16]>,
    velda_router::RouteCatalog,
    velda_upstream::UpstreamCatalog,
) {
    debug_assert!(upstreams.len() <= velda_core::MAX_UPSTREAM_TARGETS);
    debug_assert!(containers.len() <= velda_core::MAX_CONTAINER_TARGETS);
    debug_assert!(etps.len() <= velda_core::MAX_ETP_TARGETS);

    let route_catalog = velda_router::RouteCatalog::build(routes.iter().map(|r| r.id.as_str()));
    let upstream_catalog =
        velda_upstream::UpstreamCatalog::build(upstreams.iter().map(|u| u.id.as_str()));

    let lut = routes
        .iter()
        .map(|r| {
            if !r.etp.is_empty() {
                etps.iter()
                    .position(|e| e.id == r.etp)
                    .map(|i| velda_core::etp_target_id(i as u16))
                    .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID)
            } else if !r.container.is_empty() {
                containers
                    .iter()
                    .position(|c| c.id == r.container)
                    .map(|i| velda_core::container_target_id(i as u16))
                    .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID)
            } else {
                upstreams
                    .iter()
                    .position(|u| u.id == r.upstream)
                    .map(|i| velda_core::upstream_target_id(i as u16))
                    .unwrap_or(velda_core::UNASSIGNED_UPSTREAM_ID)
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();

    (lut, route_catalog, upstream_catalog)
}

pub fn build_runtime_luts(
    routes: &[RouteConfig],
    upstreams: &[UpstreamConfig],
    containers: &[ContainerSyncConfig],
    etps: &[EtpSyncConfig],
) -> Box<[u16]> {
    let (lut, route_catalog, upstream_catalog) =
        prepare_runtime_luts(routes, upstreams, containers, etps);
    velda_router::set_global_route_catalog(route_catalog);
    velda_upstream::set_global_upstream_catalog(upstream_catalog);
    lut
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_sync::domain::route::{RouteConfig, RouteMatch, RouteTimeouts};
    use velda_sync::domain::upstream::{
        EndpointConfig, LoadBalancerConfig, UpstreamConfig, UpstreamProtocolConfig,
        UpstreamTimeouts as SyncTimeouts,
    };

    #[test]
    fn build_luts() {
        let make_upstream = |id: &str, app: &str, addr: &str, weight: u32| UpstreamConfig {
            id: id.into(),
            mode: "static".into(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".into(),
                application: app.into(),
                streaming: velda_core::StreamingMode::disabled(),
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: addr.into(),
                weight,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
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
        };

        let upstreams = vec![
            make_upstream("srv-orders", "http1", "127.0.0.1:8081", 1),
            make_upstream("srv-payments", "http2", "127.0.0.1:8082", 2),
        ];

        let routes = vec![
            RouteConfig {
                id: "route-orders".into(),
                kind: "l7".into(),
                listener: "lsn-http".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/api/orders".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "srv-orders".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                plugins: vec![],
                phase_plugins: Default::default(),
            },
            RouteConfig {
                id: "route-payments".into(),
                kind: "l7".into(),
                listener: "lsn-http".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/api/payments".into()),
                    ..Default::default()
                },
                timeouts: RouteTimeouts::default(),
                upstream: "srv-payments".into(),
                container: String::new(),
                etp: String::new(),
                session_affinity: None,
                plugins: vec![],
                phase_plugins: Default::default(),
            },
        ];

        let route_to_upstream = build_runtime_luts(&routes, &upstreams, &[], &[]);

        assert_eq!(route_to_upstream.len(), 2);
        assert_eq!(route_to_upstream[0], 0);
        assert_eq!(route_to_upstream[1], 1);

        velda_router::with_route_bytes(0, |b| assert_eq!(b, b"route-orders"));
        velda_router::with_route_bytes(1, |b| assert_eq!(b, b"route-payments"));
        velda_router::with_route_bytes(velda_core::UNMATCHED_ROUTE_ID, |b| {
            assert_eq!(b, b"unmatched")
        });
        velda_upstream::with_upstream_bytes(0, |b| assert_eq!(b, b"srv-orders"));
        velda_upstream::with_upstream_bytes(1, |b| assert_eq!(b, b"srv-payments"));
        velda_upstream::with_upstream_bytes(velda_core::UNASSIGNED_UPSTREAM_ID, |b| {
            assert_eq!(b, b"unmatched")
        });
    }
}
