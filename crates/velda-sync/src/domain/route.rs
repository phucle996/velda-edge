use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use super::DomainHeader;
use super::{compile_vlda_artifact, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;

const CURRENT_COMPILER_VERSION: u32 = 4;
const TAG_ROUTES: [u8; 8] = *b"ROUTES\0\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAffinityConfig {
    #[serde(rename = "type", default = "default_affinity_type")]
    pub affinity_type: String,
    #[serde(default)]
    pub offset: u16,
    #[serde(default = "default_token_len")]
    pub len: u8,
}

fn default_affinity_type() -> String {
    "client_ip".into()
}

fn default_token_len() -> u8 {
    8
}

impl SessionAffinityConfig {
    #[inline]
    pub fn token(offset: u16, len: u8) -> Self {
        Self {
            affinity_type: "token".into(),
            offset,
            len,
        }
    }

    #[inline]
    pub fn is_token(&self) -> bool {
        self.affinity_type.eq_ignore_ascii_case("token")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutesFile {
    pub schema_version: u32,
    pub routes: Vec<RouteConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RoutePhasePlugins {
    #[serde(default)]
    pub pre_route: Vec<String>,
    #[serde(default)]
    pub pre_upstream: Vec<String>,
    #[serde(default)]
    pub post_response: Vec<String>,
}

impl RoutePhasePlugins {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pre_route.is_empty() && self.pre_upstream.is_empty() && self.post_response.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteConfig {
    pub id: String,
    pub kind: String,
    pub listener: String,
    #[serde(rename = "match")]
    pub match_rule: RouteMatch,
    #[serde(default)]
    pub timeouts: RouteTimeouts,
    #[serde(default)]
    pub upstream: String,
    #[serde(default)]
    pub container: String,
    #[serde(default)]
    pub etp: String,
    #[serde(default)]
    pub session_affinity: Option<SessionAffinityConfig>,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub phase_plugins: RoutePhasePlugins,
}

impl RouteConfig {
    #[inline]
    pub const fn listener_id(&self) -> u32 {
        velda_core::fnv1a_hash_32(self.listener.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct IngestRoutesFile {
    schema_version: u32,
    routes: Vec<IngestRouteConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct IngestRouteConfig {
    id: String,
    kind: String,
    listener: String,
    #[serde(rename = "match")]
    match_rule: RouteMatch,
    #[serde(default)]
    timeouts: RouteTimeouts,
    #[serde(default)]
    upstream: String,
    #[serde(default)]
    container: String,
    #[serde(default)]
    etp: String,
    #[serde(default)]
    session_affinity: Option<SessionAffinityConfig>,
    #[serde(default, deserialize_with = "deserialize_route_plugins")]
    plugins: (Vec<String>, RoutePhasePlugins),
}

fn deserialize_route_plugins<'de, D>(
    deserializer: D,
) -> Result<(Vec<String>, RoutePhasePlugins), D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct RoutePluginsVisitor;

    impl<'de> serde::de::Visitor<'de> for RoutePluginsVisitor {
        type Value = (Vec<String>, RoutePhasePlugins);

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str(
                "a list of plugin names or a phased object { pre_route: [...], pre_upstream: [...], post_response: [...] }",
            )
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            let mut list = Vec::new();
            while let Some(item) = seq.next_element::<String>()? {
                list.push(item);
            }
            Ok((list, RoutePhasePlugins::default()))
        }

        fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
        where
            M: serde::de::MapAccess<'de>,
        {
            let mut pre_route = Vec::new();
            let mut pre_upstream = Vec::new();
            let mut post_response = Vec::new();

            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    "pre_route" => {
                        pre_route = map.next_value::<Vec<String>>()?;
                    }
                    "pre_upstream" => {
                        pre_upstream = map.next_value::<Vec<String>>()?;
                    }
                    "post_response" => {
                        post_response = map.next_value::<Vec<String>>()?;
                    }
                    _ => {
                        let _ = map.next_value::<serde_json::Value>()?;
                    }
                }
            }

            let mut result =
                Vec::with_capacity(pre_route.len() + pre_upstream.len() + post_response.len());
            result.extend(pre_route.iter().cloned());
            result.extend(pre_upstream.iter().cloned());
            result.extend(post_response.iter().cloned());
            Ok((
                result,
                RoutePhasePlugins {
                    pre_route,
                    pre_upstream,
                    post_response,
                },
            ))
        }
    }

    deserializer.deserialize_any(RoutePluginsVisitor)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RouteMatch {
    pub host: Option<String>,
    pub path: Option<String>,
    pub path_prefix: Option<String>,
    pub protocol: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RouteTimeouts {
    pub downstream_idle_ms: Option<u64>,
}

pub fn parse_routes(payload: &[u8]) -> Result<Vec<RouteConfig>, SyncError> {
    let file: IngestRoutesFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "routes".into(),
            reason: e.to_string(),
        })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "routes".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file
        .routes
        .into_iter()
        .map(|r| RouteConfig {
            id: r.id,
            kind: r.kind,
            listener: r.listener,
            match_rule: r.match_rule,
            timeouts: r.timeouts,
            upstream: r.upstream,
            container: r.container,
            etp: r.etp,
            session_affinity: r.session_affinity,
            plugins: r.plugins.0,
            phase_plugins: r.plugins.1,
        })
        .collect())
}

pub fn validate_routes(routes: &mut [RouteConfig]) -> Result<(), SyncError> {
    let mut seen_ids = HashSet::with_capacity(routes.len());

    for route in routes {
        trim_in_place(&mut route.id);
        trim_in_place(&mut route.kind);
        route.kind.make_ascii_lowercase();
        trim_in_place(&mut route.listener);
        trim_in_place(&mut route.upstream);
        trim_in_place(&mut route.container);
        trim_in_place(&mut route.etp);

        if route.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: "Route ID cannot be empty".into(),
            });
        }

        if !seen_ids.insert(route.id.as_str()) {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!("Duplicate route ID '{}'", route.id),
            });
        }

        let is_l7 = route.kind == "l7";
        let is_l4 = route.kind == "l4";
        if !is_l7 && !is_l4 {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' has invalid kind '{}'; must be explicitly 'l7' or 'l4'",
                    route.id, route.kind
                ),
            });
        }

        if route.listener.is_empty() {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!("Route '{}' must specify a non-empty listener", route.id),
            });
        }

        let target_count = usize::from(!route.upstream.is_empty())
            + usize::from(!route.container.is_empty())
            + usize::from(!route.etp.is_empty());
        if target_count != 1 {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' must specify exactly one target: 'upstream', 'container', or 'etp'",
                    route.id
                ),
            });
        }
        if !route.container.is_empty() && is_l4 {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' is L4 and cannot target container '{}'; containers are strictly L7 HTTP targets",
                    route.id, route.container
                ),
            });
        }
        if !route.etp.is_empty() && !is_l4 {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' targets ETP '{}' and must use kind 'l4'",
                    route.id, route.etp
                ),
            });
        }

        if is_l7 {
            let has_match = route
                .match_rule
                .host
                .as_ref()
                .map(|h| !h.trim().is_empty())
                .unwrap_or(false)
                || route
                    .match_rule
                    .path
                    .as_ref()
                    .map(|p| !p.trim().is_empty())
                    .unwrap_or(false)
                || route
                    .match_rule
                    .path_prefix
                    .as_ref()
                    .map(|p| !p.trim().is_empty())
                    .unwrap_or(false);

            if !has_match {
                return Err(SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}' is L7 but specifies no host, path, or path_prefix match rule",
                        route.id
                    ),
                });
            }
        }

        if is_l4 {
            let has_proto = route
                .match_rule
                .protocol
                .as_ref()
                .map(|p| !p.trim().is_empty())
                .unwrap_or(false);

            if !has_proto {
                return Err(SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}' is L4 but specifies no protocol match rule",
                        route.id
                    ),
                });
            }
        }

        if let Some(affinity) = &mut route.session_affinity {
            trim_in_place(&mut affinity.affinity_type);
            affinity.affinity_type.make_ascii_lowercase();

            let is_udp = is_l4
                && route
                    .match_rule
                    .protocol
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case("udp"));

            if !is_udp {
                return Err(SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}': session_affinity is strictly supported for L4 UDP routes only; TCP and L7 routes must not declare session_affinity",
                        route.id
                    ),
                });
            }

            if affinity.is_token() {
                if affinity.len == 0 || affinity.len > 16 {
                    return Err(SyncError::Validation {
                        domain: "routes".into(),
                        reason: format!(
                            "Route '{}': session_affinity token length must be between 1 and 16 bytes, found {}",
                            route.id, affinity.len
                        ),
                    });
                }
                if (affinity.offset as usize)
                    .checked_add(affinity.len as usize)
                    .is_none_or(|end| end > 65535)
                {
                    return Err(SyncError::Validation {
                        domain: "routes".into(),
                        reason: format!(
                            "Route '{}': session_affinity token offset + len exceeds maximum datagram boundary (65535)",
                            route.id
                        ),
                    });
                }
            } else if !affinity.affinity_type.eq_ignore_ascii_case("client_ip") {
                return Err(SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}': unsupported session_affinity type '{}'; must be 'token' or 'client_ip'",
                        route.id, affinity.affinity_type
                    ),
                });
            }
        }

        if let Some(prefix) = &route.match_rule.path_prefix
            && !prefix.starts_with('/')
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' path_prefix '{}' must start with '/'",
                    route.id, prefix
                ),
            });
        }

        if let Some(path) = &route.match_rule.path
            && !path.starts_with('/')
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!("Route '{}' path '{}' must start with '/'", route.id, path),
            });
        }
    }

    Ok(())
}

pub fn validate_routes_with_listeners(
    routes: &[RouteConfig],
    listeners: &[super::listener::ListenerConfig],
) -> Result<(), SyncError> {
    let listener_map: HashMap<&str, (&str, &str)> = listeners
        .iter()
        .map(|l| {
            (
                l.id.as_str(),
                (
                    l.application.protocol.as_str(),
                    l.transport.protocol.as_str(),
                ),
            )
        })
        .collect();

    for route in routes {
        let Some(&(listener_proto, listener_transport)) = listener_map.get(route.listener.as_str())
        else {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' references unknown listener ID '{}'",
                    route.id, route.listener
                ),
            });
        };
        if route.session_affinity.is_some()
            && (!matches!(listener_proto, "raw" | "udp")
                || !listener_transport.eq_ignore_ascii_case("udp"))
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}': session_affinity cannot be applied to listener '{}' (transport='{}', app='{}'); strictly L4 UDP listeners only",
                    route.id, route.listener, listener_transport, listener_proto
                ),
            });
        }
        if !route.container.is_empty()
            && !matches!(listener_proto, "http" | "http1" | "http2" | "http3")
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' targets container '{}' on listener '{}' (protocol '{}'); containers require an HTTP listener",
                    route.id, route.container, route.listener, listener_proto
                ),
            });
        }
        if !route.etp.is_empty()
            && (listener_proto != "etp" || !listener_transport.eq_ignore_ascii_case("tcp"))
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' targets ETP '{}' on listener '{}' ({}/{}); ETP routes require an L4 TCP 'etp' listener",
                    route.id, route.etp, route.listener, listener_transport, listener_proto
                ),
            });
        }
        if listener_proto == "etp" && route.etp.is_empty() {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' on ETP listener '{}' must target an 'etp'",
                    route.id, route.listener
                ),
            });
        }
    }
    Ok(())
}

pub fn validate_routes_with_etps(
    routes: &[RouteConfig],
    etps: &[super::etp::EtpSyncConfig],
) -> Result<(), SyncError> {
    let ids: HashSet<&str> = etps.iter().map(|e| e.id.as_str()).collect();
    for route in routes {
        if !route.etp.is_empty() && !ids.contains(route.etp.as_str()) {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' references unknown ETP ID '{}'",
                    route.id, route.etp
                ),
            });
        }
    }
    Ok(())
}

pub fn validate_routes_with_containers(
    routes: &[RouteConfig],
    containers: &[super::container::ContainerSyncConfig],
) -> Result<(), SyncError> {
    let ids: HashSet<&str> = containers.iter().map(|c| c.id.as_str()).collect();
    for route in routes {
        if !route.container.is_empty() && !ids.contains(route.container.as_str()) {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' references unknown container ID '{}'",
                    route.id, route.container
                ),
            });
        }
    }
    Ok(())
}

fn check_plugin_protocol_family(
    route: &RouteConfig,
    plugin: &super::plugin::PluginConfig,
    expected_proto: &str,
    listener_proto: Option<&str>,
) -> Result<(), SyncError> {
    if let Some(proto) = &route.match_rule.protocol {
        let proto_lower = proto.to_ascii_lowercase();
        if expected_proto == "grpc" && proto_lower != "grpc" {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}': plugin '{}' (kind '{}') can only be applied to 'grpc' routes, found protocol '{}'",
                    route.id, plugin.id, plugin.kind, proto
                ),
            });
        }
        if expected_proto == "http"
            && matches!(proto_lower.as_str(), "grpc" | "raw" | "tcp" | "udp")
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}': plugin '{}' (kind '{}') cannot be applied to '{}' routes; only HTTP family is supported",
                    route.id, plugin.id, plugin.kind, proto
                ),
            });
        }
    }

    if let Some(l_proto) = listener_proto {
        let is_mismatch = match expected_proto {
            "http" => !matches!(l_proto, "http" | "http1" | "http2" | "http3"),
            "grpc" => l_proto != "grpc",
            "l7" => !matches!(l_proto, "http" | "http1" | "http2" | "http3" | "grpc"),
            "raw" => !matches!(l_proto, "raw" | "tcp" | "udp"),
            other => l_proto != other,
        };
        if is_mismatch {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' targets listener '{}' with application protocol '{}', but configures plugin '{}' (kind '{}') which is strictly restricted to '{}'",
                    route.id, route.listener, l_proto, plugin.id, plugin.kind, expected_proto
                ),
            });
        }
    }
    Ok(())
}

pub fn validate_routes_with_plugins(
    routes: &[RouteConfig],
    plugins: &[super::plugin::PluginConfig],
    listeners: &[super::listener::ListenerConfig],
) -> Result<(), SyncError> {
    let plugin_map: HashMap<&str, &super::plugin::PluginConfig> =
        plugins.iter().map(|p| (p.id.as_str(), p)).collect();
    let listener_map: HashMap<&str, &super::listener::ListenerConfig> =
        listeners.iter().map(|l| (l.id.as_str(), l)).collect();

    for route in routes {
        if route.phase_plugins.pre_route.len() > velda_plugin::MAX_PHASE_PLUGINS
            || route.phase_plugins.pre_upstream.len() > velda_plugin::MAX_PHASE_PLUGINS
            || route.phase_plugins.post_response.len() > velda_plugin::MAX_PHASE_PLUGINS
        {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' exceeds max {} plugins per phase",
                    route.id,
                    velda_plugin::MAX_PHASE_PLUGINS
                ),
            });
        }
        let listener_proto = listener_map
            .get(route.listener.as_str())
            .map(|l| l.application.protocol.as_str());

        for plugin_id in &route.plugins {
            let plugin = plugin_map.get(plugin_id.as_str()).copied().ok_or_else(|| {
                SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}' references unknown plugin ID '{plugin_id}'",
                        route.id
                    ),
                }
            })?;

            if velda_plugin::background::owns_kind(&plugin.kind) {
                return Err(SyncError::Validation {
                    domain: "routes".into(),
                    reason: format!(
                        "Route '{}' cannot attach background plugin '{}' (kind '{}')",
                        route.id, plugin.id, plugin.kind
                    ),
                });
            }

            if let Some(expected_proto) =
                velda_plugin::canonical_protocol_family_for_kind(&plugin.kind)
            {
                check_plugin_protocol_family(route, plugin, expected_proto, listener_proto)?;
            }
        }
    }
    Ok(())
}

pub fn compile_routes_to_binary(
    routes: &[RouteConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    compile_vlda_artifact(
        "routes",
        TAG_ROUTES,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        routes.len().saturating_mul(128),
        routes,
    )
}

pub fn unpack_routes_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<RouteConfig>), SyncError> {
    unpack_vlda_artifact("routes", TAG_ROUTES, None, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_route(id: &str, kind: &str, listener: &str, match_rule: RouteMatch) -> RouteConfig {
        RouteConfig {
            id: id.into(),
            kind: kind.into(),
            listener: listener.into(),
            match_rule,
            timeouts: Default::default(),
            upstream: "users".into(),
            container: String::new(),
            etp: String::new(),
            session_affinity: None,
            plugins: vec![],
            phase_plugins: RoutePhasePlugins::default(),
        }
    }

    #[test]
    fn parse_and_validate() {
        let json = r#"{
            "schema_version": 1,
            "routes": [{
                "id": " api ",
                "kind": "l7",
                "listener": "https",
                "match": { "host": "api.example.com", "path_prefix": "/api" },
                "upstream": " users "
            }]
        }"#;

        let mut routes = parse_routes(json.as_bytes()).unwrap();
        assert_eq!(routes.len(), 1);
        validate_routes(&mut routes).unwrap();
        assert_eq!(routes[0].id, "api");
        assert_eq!(routes[0].upstream, "users");
    }

    #[test]
    fn reject_invalid_routes() {
        let cases = [
            sample_route(
                "r1",
                "l7",
                "http",
                RouteMatch {
                    path_prefix: Some("invalid_path".into()),
                    ..Default::default()
                },
            ),
            sample_route(
                "r1",
                "invalid_kind",
                "http",
                RouteMatch {
                    host: Some("example.com".into()),
                    ..Default::default()
                },
            ),
            sample_route("r1", "l7", "http", RouteMatch::default()),
        ];

        for route in cases {
            assert!(matches!(
                validate_routes(&mut [route]),
                Err(SyncError::Validation { .. })
            ));
        }
    }

    #[test]
    fn binary_roundtrip() {
        let routes = vec![RouteConfig {
            id: "api".into(),
            kind: "l7".into(),
            listener: "https".into(),
            match_rule: RouteMatch {
                host: Some("api.example.com".into()),
                path_prefix: Some("/api".into()),
                ..Default::default()
            },
            timeouts: RouteTimeouts {
                downstream_idle_ms: Some(30000),
            },
            upstream: "backend".into(),
            container: String::new(),
            etp: String::new(),
            session_affinity: None,
            plugins: vec!["rate-limit".into()],
            phase_plugins: RoutePhasePlugins::default(),
        }];

        let binary = compile_routes_to_binary(&routes, 42, [0x22u8; 32]).unwrap();
        let (header, restored) = unpack_routes_from_binary(&binary).unwrap();
        assert_eq!(header.revision, 42);
        assert_eq!(restored, routes);
    }

    #[test]
    fn parse_phased_plugins() {
        let phased_json = br#"{
            "schema_version": 1,
            "routes": [
                {
                    "id": "phased-api",
                    "kind": "l7",
                    "listener": "http-in",
                    "match": { "path_prefix": "/api" },
                    "upstream": "users",
                    "plugins": {
                        "pre_upstream": ["jwt_auth", "rate_limit"],
                        "post_response": ["security_headers", "cors"]
                    }
                },
                {
                    "id": "flat-api",
                    "kind": "l7",
                    "listener": "http-in",
                    "match": { "path_prefix": "/flat" },
                    "upstream": "users",
                    "plugins": ["jwt_auth", "rate_limit"]
                }
            ]
        }"#;

        let routes = parse_routes(phased_json).unwrap();
        assert_eq!(routes.len(), 2);
        assert_eq!(
            routes[0].plugins,
            vec!["jwt_auth", "rate_limit", "security_headers", "cors"]
        );
        assert_eq!(routes[1].plugins, vec!["jwt_auth", "rate_limit"]);
    }

    #[test]
    fn plugin_protocol_compatibility() {
        use super::super::listener::{
            ListenerApplicationConfig, ListenerConfig, ListenerTransportConfig,
        };

        let mk_listener = |id: &str, addr: &str, proto: &str| ListenerConfig {
            id: id.into(),
            address: addr.into(),
            transport: ListenerTransportConfig {
                protocol: "tcp".into(),
            },
            application: ListenerApplicationConfig {
                protocol: proto.into(),
                version: None,
                streaming: velda_core::StreamingMode::DISABLED,
            },
            tls: Default::default(),
            http1: None,
            http2: None,
            http3: None,
            grpc: None,
            raw: None,
            telemetry_sampling: None,
        };
        let mk_plugin = |id: &str, kind: &str| crate::domain::plugin::PluginConfig {
            id: id.into(),
            kind: kind.into(),
            config: serde_json::json!({}),
        };

        let listeners = vec![
            mk_listener("grpc-in", "0.0.0.0:50051", "grpc"),
            mk_listener("http-in", "0.0.0.0:80", "http"),
            mk_listener("raw-in", "0.0.0.0:9000", "raw"),
        ];
        let plugins = vec![
            mk_plugin("fi-edge", "fault_injection"),
            mk_plugin("cache-lookup-edge", "http_cache_lookup"),
            mk_plugin("cache-store-edge", "http_cache_store"),
            mk_plugin("resp-mut-edge", "response_header_mutation"),
            mk_plugin("term-edge", "request_termination"),
            mk_plugin("bg-metrics", "metrics_exporter"),
        ];

        let mut grpc_r = sample_route(
            "grpc-route",
            "l7",
            "grpc-in",
            RouteMatch {
                path_prefix: Some("/order.v1.OrderService".into()),
                protocol: Some("grpc".into()),
                ..Default::default()
            },
        );
        grpc_r.plugins = vec!["fi-edge".into()];
        let mut http_r = sample_route(
            "http-route",
            "l7",
            "http-in",
            RouteMatch {
                path_prefix: Some("/api/v1".into()),
                ..Default::default()
            },
        );
        http_r.plugins = vec!["fi-edge".into()];
        assert!(validate_routes_with_plugins(&[grpc_r, http_r], &plugins, &listeners).is_ok());

        let mut raw_r = sample_route("bad-raw-route", "l4", "raw-in", RouteMatch::default());
        raw_r.plugins = vec!["fi-edge".into()];
        assert!(
            validate_routes_with_plugins(&[raw_r], &plugins, &listeners)
                .unwrap_err()
                .to_string()
                .contains("strictly restricted to 'l7'")
        );

        let mut grpc_http_r = sample_route(
            "bad-grpc-cache",
            "l7",
            "grpc-in",
            RouteMatch {
                path_prefix: Some("/order.v1.OrderService".into()),
                ..Default::default()
            },
        );
        grpc_http_r.plugins = vec![
            "cache-lookup-edge".into(),
            "cache-store-edge".into(),
            "resp-mut-edge".into(),
        ];
        assert!(
            validate_routes_with_plugins(&[grpc_http_r], &plugins, &listeners)
                .unwrap_err()
                .to_string()
                .contains("strictly restricted to 'http'")
        );

        let mut grpc_term_r = sample_route(
            "bad-grpc-term",
            "l7",
            "grpc-in",
            RouteMatch {
                path_prefix: Some("/order.v1.OrderService".into()),
                ..Default::default()
            },
        );
        grpc_term_r.plugins = vec!["term-edge".into()];
        assert!(
            validate_routes_with_plugins(&[grpc_term_r], &plugins, &listeners)
                .unwrap_err()
                .to_string()
                .contains("strictly restricted to 'http'")
        );

        let mut bg_r = sample_route("bad-bg", "l7", "http-in", RouteMatch::default());
        bg_r.plugins = vec!["bg-metrics".into()];
        assert!(validate_routes_with_plugins(&[bg_r], &plugins, &listeners).is_err());

        let mut unknown_r = sample_route("bad-unknown", "l7", "http-in", RouteMatch::default());
        unknown_r.plugins = vec!["non-existent-id".into()];
        assert!(validate_routes_with_plugins(&[unknown_r], &plugins, &listeners).is_err());
    }

    #[test]
    fn udp_session_affinity() {
        let json = br#"{
            "schema_version": 1,
            "routes": [{
                "id": "game-udp",
                "kind": "l4",
                "listener": "game-in",
                "match": { "protocol": "udp" },
                "session_affinity": { "type": "token", "offset": 0, "len": 8 },
                "upstream": "game-servers"
            }]
        }"#;
        let mut routes = parse_routes(json).unwrap();
        assert_eq!(
            routes[0].session_affinity,
            Some(SessionAffinityConfig::token(0, 8))
        );
        assert!(validate_routes(&mut routes).is_ok());

        let mut tcp_r = sample_route(
            "tcp-route",
            "l4",
            "tcp-in",
            RouteMatch {
                protocol: Some("tcp".into()),
                ..Default::default()
            },
        );
        tcp_r.session_affinity = Some(SessionAffinityConfig::token(0, 8));
        assert!(
            validate_routes(&mut [tcp_r])
                .unwrap_err()
                .to_string()
                .contains("strictly supported for L4 UDP routes only")
        );

        let mut l7_r = sample_route(
            "http-route",
            "l7",
            "http-in",
            RouteMatch {
                path_prefix: Some("/api".into()),
                ..Default::default()
            },
        );
        l7_r.session_affinity = Some(SessionAffinityConfig::token(0, 8));
        assert!(validate_routes(&mut [l7_r]).is_err());

        let mut bad_len = sample_route(
            "game-route-len",
            "l4",
            "udp-game",
            RouteMatch {
                protocol: Some("udp".into()),
                ..Default::default()
            },
        );
        bad_len.session_affinity = Some(SessionAffinityConfig::token(0, 32));
        assert!(validate_routes(&mut [bad_len]).is_err());
    }
}
