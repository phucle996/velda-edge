use std::time::Duration;

use velda_core::Endpoint;
use velda_discovery::Discovery;
use velda_lb::RoundRobin;
use velda_upstream::{Upstream, UpstreamTimeouts};

#[tokio::test]
async fn explicit_round_robin() {
    let ep1 = (
        velda_core::lut::ip::v4_to_u128(0x0A00_0001),
        8080u16.to_be(),
    );
    let ep2 = (
        velda_core::lut::ip::v4_to_u128(0x0A00_0002),
        8080u16.to_be(),
    );
    let ep3 = (
        velda_core::lut::ip::v4_to_u128(0x0A00_0003),
        8080u16.to_be(),
    );

    let endpoints = vec![
        Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
        Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
        Endpoint::from_v4([10, 0, 0, 3], 8080, 1),
    ];

    let discovery = Discovery::new_explicit(endpoints);
    let timeouts = UpstreamTimeouts::tcp(Duration::from_millis(500), Duration::from_secs(30));
    let upstream = Upstream::new(
        "explicit-svc",
        "tcp",
        discovery,
        RoundRobin::new(),
        timeouts,
    );

    assert_eq!(upstream.select_endpoint().unwrap(), ep1);
    assert_eq!(upstream.select_endpoint().unwrap(), ep2);
    assert_eq!(upstream.select_endpoint().unwrap(), ep3);
}

#[tokio::test]
async fn passive_failover() {
    let ep1 = (
        velda_core::lut::ip::v4_to_u128(0x0A00_0001),
        8080u16.to_be(),
    );
    let ep2 = (
        velda_core::lut::ip::v4_to_u128(0x0A00_0002),
        8080u16.to_be(),
    );

    let discovery = Discovery::new_explicit(vec![
        Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
        Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
    ]);

    let timeouts = UpstreamTimeouts::tcp(Duration::from_millis(500), Duration::from_secs(30));
    let upstream = Upstream::new(
        "failover-svc",
        "tcp",
        discovery,
        RoundRobin::new(),
        timeouts,
    )
    .with_health_config(velda_upstream::HealthConfig::passive_only(
        1,
        Duration::from_secs(10),
    ));

    let res = upstream
        .execute(|ep| async move {
            if ep == ep1 {
                Err("simulated connection failure")
            } else {
                Ok(ep)
            }
        })
        .await
        .unwrap();

    assert_eq!(res, ep2);
    assert!(!upstream.health().is_healthy(&ep1));
    assert!(upstream.health().is_healthy(&ep2));
}

#[tokio::test]
async fn prune_retired() {
    let ep2 = (
        velda_core::lut::ip::v4_to_u128(0x7F00_0001),
        8081u16.to_be(),
    );
    let discovery = Discovery::new_explicit(vec![
        Endpoint::from_v4([127, 0, 0, 1], 8080, 1),
        Endpoint::from_v4([127, 0, 0, 1], 8081, 1),
    ]);

    let timeouts = UpstreamTimeouts::tcp(Duration::from_millis(500), Duration::from_secs(30));
    let health_config = velda_upstream::HealthConfig::passive_only(1, Duration::from_secs(10));
    let upstream = Upstream::new(
        "prune-svc",
        "tcp",
        discovery.clone(),
        RoundRobin::new(),
        timeouts,
    )
    .with_health_config(health_config);

    upstream.health().record_failure(&ep2);
    assert!(upstream.health().has_record(&ep2));

    discovery.update_endpoints(vec![Endpoint::from_v4([127, 0, 0, 1], 8080, 1)], 2);
    upstream.prune_retired_endpoints();
    assert!(!upstream.health().has_record(&ep2));
}
