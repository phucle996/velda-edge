use crate::SyncError;
use crate::domain::{listener, plugin, route, upstream};

pub fn validate_streaming_policy(
    listeners: &[listener::ListenerConfig],
    routes: &[route::RouteConfig],
    upstreams: &[upstream::UpstreamConfig],
) -> Result<(), SyncError> {
    for route in routes {
        if !route.container.is_empty() || !route.etp.is_empty() {
            continue;
        }
        let Some(listener) = listeners.iter().find(|l| l.id == route.listener) else {
            continue;
        };
        let Some(upstream) = upstreams.iter().find(|u| u.id == route.upstream) else {
            continue;
        };

        let listener_streaming = listener.application.streaming;
        let upstream_streaming = upstream.protocol.streaming;

        if upstream_streaming.client && !listener_streaming.client {
            return Err(SyncError::Validation {
                domain: "streaming".into(),
                reason: format!(
                    "Route '{}': Upstream '{}' requires client streaming, but Listener '{}' has client streaming disabled",
                    route.id, upstream.id, listener.id
                ),
            });
        }

        if upstream_streaming.server && !listener_streaming.server {
            return Err(SyncError::Validation {
                domain: "streaming".into(),
                reason: format!(
                    "Route '{}': Upstream '{}' requires server streaming, but Listener '{}' has server streaming disabled",
                    route.id, upstream.id, listener.id
                ),
            });
        }
    }

    Ok(())
}

pub fn validate_target_upstream_references(
    plugins: &[plugin::PluginConfig],
    upstreams: &[upstream::UpstreamConfig],
) -> Result<(), SyncError> {
    for p in plugins {
        let field = match p.kind.as_str() {
            "canary" => "canary_upstream",
            "request_mirror" => "mirror_upstream",
            _ => continue,
        };
        if let Some(target) = p.config.get(field).and_then(|v| v.as_str()) {
            let target = target.trim();
            if !upstreams.iter().any(|u| u.id == target) {
                return Err(SyncError::Validation {
                    domain: "plugins".into(),
                    reason: format!(
                        "Plugin '{}' (kind '{}') targets {field} '{target}', which does not exist in upstreams",
                        p.id, p.kind
                    ),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StreamingMode;
    use crate::domain::listener::{
        ListenerApplicationConfig, ListenerConfig, ListenerTlsConfig, ListenerTransportConfig,
    };
    use crate::domain::route::{RouteConfig, RouteMatch, RouteTimeouts};
    use crate::domain::upstream::{
        EndpointConfig, LoadBalancerConfig, UpstreamConfig, UpstreamProtocolConfig,
        UpstreamTimeouts,
    };

    fn make_listener(id: &str, streaming: StreamingMode) -> ListenerConfig {
        ListenerConfig {
            id: id.into(),
            address: "127.0.0.1:80".into(),
            transport: ListenerTransportConfig {
                protocol: "tcp".into(),
            },
            application: ListenerApplicationConfig {
                protocol: "http1".into(),
                version: None,
                streaming,
            },
            tls: ListenerTlsConfig { enabled: false },
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            raw: None,
            telemetry_sampling: None,
        }
    }

    fn make_upstream(id: &str, streaming: StreamingMode) -> UpstreamConfig {
        UpstreamConfig {
            id: id.into(),
            mode: "endpoints".into(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".into(),
                application: "http1".into(),
                streaming,
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: "127.0.0.1:8080".into(),
                weight: 100,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
            },
            timeouts: UpstreamTimeouts {
                connect_ms: 100,
                idle_ms: 1000,
                request_ms: None,
            },
            health_check: None,
            tls: None,
            pool: None,
            buffer: None,
        }
    }

    fn make_route(id: &str, listener: &str, upstream: &str) -> RouteConfig {
        RouteConfig {
            id: id.into(),
            kind: "l7".into(),
            listener: listener.into(),
            match_rule: RouteMatch::default(),
            timeouts: RouteTimeouts::default(),
            upstream: upstream.into(),
            container: String::new(),
            etp: String::new(),
            session_affinity: None,
            plugins: vec![],
            phase_plugins: Default::default(),
        }
    }

    #[test]
    fn allow_subset_streaming() {
        let listeners = vec![make_listener("l1", StreamingMode::DUPLEX)];
        let routes = vec![make_route("r1", "l1", "u1")];

        for mode in [StreamingMode::DISABLED, StreamingMode::SERVER] {
            let upstreams = vec![make_upstream("u1", mode)];
            assert!(validate_streaming_policy(&listeners, &routes, &upstreams).is_ok());
        }
    }

    #[test]
    fn reject_disallowed_streaming() {
        let listeners = vec![make_listener("l1", StreamingMode::DISABLED)];
        let routes = vec![make_route("r1", "l1", "u1")];

        let err = validate_streaming_policy(
            &listeners,
            &routes,
            &[make_upstream("u1", StreamingMode::SERVER)],
        )
        .unwrap_err();
        assert!(matches!(err, SyncError::Validation { .. }));
        assert!(err.to_string().contains("requires server streaming"));

        let err = validate_streaming_policy(
            &listeners,
            &routes,
            &[make_upstream("u1", StreamingMode::CLIENT)],
        )
        .unwrap_err();
        assert!(matches!(err, SyncError::Validation { .. }));
        assert!(err.to_string().contains("requires client streaming"));
    }
}
