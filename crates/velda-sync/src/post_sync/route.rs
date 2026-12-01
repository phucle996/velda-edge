use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::SyncError;

// ============================================================================
// Binary Protocol Constants & Domain Header
// ============================================================================

pub const MAGIC_BYTES: [u8; 4] = *b"VLDA";
pub const CURRENT_FORMAT_VERSION: u32 = 1;
pub const CURRENT_COMPILER_VERSION: u32 = 1;
pub const TAG_ROUTES: [u8; 8] = *b"ROUTES\0\0";

/// Self-describing binary header prepended to routes.bin.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainHeader {
    pub magic: [u8; 4],
    pub format_version: u32,
    pub compiler_version: u32,
    pub schema_version: u32,
    pub domain_tag: [u8; 8],
    pub revision: u64,
    pub source_checksum: [u8; 32],
    pub payload_size: u64,
    pub payload_checksum: [u8; 32],
}

pub const DOMAIN_HEADER_SIZE: usize = std::mem::size_of::<DomainHeader>();

// ============================================================================
// Phase 1: Entity & Schema Definitions
// ============================================================================

/// Session affinity strategy for L4 UDP stateful routing declared in routes.json.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAffinityConfig {
    /// Strategy type: "client_ip" (pure L4 default) or "token" (payload token affinity).
    #[serde(rename = "type", default = "default_affinity_type")]
    pub affinity_type: String,
    /// Byte offset into the UDP payload (used when type is "token").
    #[serde(default)]
    pub offset: u16,
    /// Token byte length (1..=16, used when type is "token").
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
    /// Creates a token-based payload session affinity configuration.
    #[inline]
    pub fn token(offset: u16, len: u8) -> Self {
        Self {
            affinity_type: "token".into(),
            offset,
            len,
        }
    }

    /// Creates a client-IP based pure L4 session affinity configuration.
    #[inline]
    pub fn client_ip() -> Self {
        Self {
            affinity_type: "client_ip".into(),
            offset: 0,
            len: 8,
        }
    }

    /// Returns true if this configuration uses payload token affinity.
    #[inline]
    pub fn is_token(&self) -> bool {
        self.affinity_type.eq_ignore_ascii_case("token")
    }

    /// Returns true if this configuration uses standard client IP affinity.
    #[inline]
    pub fn is_client_ip(&self) -> bool {
        self.affinity_type.eq_ignore_ascii_case("client_ip")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutesFile {
    pub schema_version: u32,
    pub routes: Vec<RouteConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteConfig {
    pub id: String,
    pub kind: String, // "l7" or "l4"
    pub listener: String,
    #[serde(rename = "match")]
    pub match_rule: RouteMatch,
    #[serde(default)]
    pub timeouts: RouteTimeouts,
    pub upstream: String, // Logical target name; resolved dynamically at runtime
    #[serde(default)]
    pub session_affinity: Option<SessionAffinityConfig>,
    #[serde(default)]
    pub plugins: Vec<String>,
}

impl RouteConfig {
    /// Returns the deterministic 32-bit FNV-1a listener ID compiled from `self.listener`.
    #[inline]
    pub const fn listener_id(&self) -> u32 {
        velda_core::fnv1a_hash_32(self.listener.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct IngestRoutesFile {
    pub schema_version: u32,
    pub routes: Vec<IngestRouteConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct IngestRouteConfig {
    pub id: String,
    pub kind: String,
    pub listener: String,
    #[serde(rename = "match")]
    pub match_rule: RouteMatch,
    #[serde(default)]
    pub timeouts: RouteTimeouts,
    pub upstream: String,
    #[serde(default)]
    pub session_affinity: Option<SessionAffinityConfig>,
    #[serde(default, deserialize_with = "deserialize_route_plugins")]
    pub plugins: Vec<String>,
}

fn deserialize_route_plugins<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct RoutePluginsVisitor;

    impl<'de> serde::de::Visitor<'de> for RoutePluginsVisitor {
        type Value = Vec<String>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str(
                "a list of plugin names or a phased object { pre_upstream: [...], post_response: [...] }",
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
            Ok(list)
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
            result.extend(pre_route);
            result.extend(pre_upstream);
            result.extend(post_response);
            Ok(result)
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

// ============================================================================
// Phase 2: Ingest & Parse (JSON -> Typed Struct)
// ============================================================================

/// Parses raw JSON into route configurations.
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
            session_affinity: r.session_affinity,
            plugins: r.plugins,
        })
        .collect())
}

// ============================================================================
// Phase 3: Integrity Check & Semantic Validation
#[inline]
fn trim_in_place(s: &mut String) {
    let trimmed_len = s.trim().len();
    if trimmed_len != s.len() {
        *s = s.trim().to_string();
    }
}

/// Validates route configuration rules locally without silent fallbacks.
pub fn validate_routes(routes: &mut [RouteConfig]) -> Result<(), SyncError> {
    let mut seen_ids = HashSet::with_capacity(routes.len());

    for route in routes {
        trim_in_place(&mut route.id);
        trim_in_place(&mut route.kind);
        route.kind.make_ascii_lowercase();
        trim_in_place(&mut route.listener);
        trim_in_place(&mut route.upstream);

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

        if route.upstream.is_empty() {
            return Err(SyncError::Validation {
                domain: "routes".into(),
                reason: format!(
                    "Route '{}' must specify a non-empty upstream target",
                    route.id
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

        // Session affinity is strictly for L4 UDP routes; reject on TCP, L7, etc.
        if let Some(affinity) = &mut route.session_affinity {
            trim_in_place(&mut affinity.affinity_type);
            affinity.affinity_type.make_ascii_lowercase();

            let is_udp = is_l4
                && route
                    .match_rule
                    .protocol
                    .as_deref()
                    .map(|p| p.eq_ignore_ascii_case("udp"))
                    .unwrap_or(false);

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
            } else if !affinity.is_client_ip() {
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

/// Validates cross-domain compatibility between routes and listeners (non-plugin fields).
pub fn validate_routes_with_listeners(
    routes: &[RouteConfig],
    listeners: &[super::listener::ListenerConfig],
) -> Result<(), SyncError> {
    use std::collections::HashMap;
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
        if let Some(&(listener_proto, listener_transport)) =
            listener_map.get(route.listener.as_str())
            && route.session_affinity.is_some()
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

/// Validates every plugin ID referenced by `routes` against resolved `plugins` and `listeners`.
pub fn validate_routes_with_plugins(
    routes: &[RouteConfig],
    plugins: &[super::plugin::PluginConfig],
    listeners: &[super::listener::ListenerConfig],
) -> Result<(), SyncError> {
    use std::collections::HashMap;
    let plugin_map: HashMap<&str, &super::plugin::PluginConfig> =
        plugins.iter().map(|p| (p.id.as_str(), p)).collect();
    let listener_map: HashMap<&str, &super::listener::ListenerConfig> =
        listeners.iter().map(|l| (l.id.as_str(), l)).collect();

    for route in routes {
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
                super::plugin::canonical_protocol_family_for_kind(&plugin.kind)
            {
                check_plugin_protocol_family(route, plugin, expected_proto, listener_proto)?;
            }
        }
    }
    Ok(())
}

// ============================================================================
// Phase 4: Binary Compilation & Unpack (DomainHeader + Bincode)
// ============================================================================

/// Compiles route configurations into a self-describing binary artifact (routes.bin).
pub fn compile_routes_to_binary(
    routes: &[RouteConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    // OPTIMIZATION: Pre-allocate contiguous buffer with estimated capacity (header + 128B per route)
    // to avoid multiple vector reallocations during streaming bincode serialization.
    let estimated_cap = DOMAIN_HEADER_SIZE + routes.len().saturating_mul(128);
    let mut binary_output = Vec::with_capacity(estimated_cap);
    binary_output.resize(DOMAIN_HEADER_SIZE, 0);

    bincode::serialize_into(&mut binary_output, routes).map_err(|e| SyncError::Compile {
        domain: "routes".into(),
        reason: e.to_string(),
    })?;

    let payload_len = binary_output.len() - DOMAIN_HEADER_SIZE;
    let mut hasher = Sha256::new();
    hasher.update(&binary_output[DOMAIN_HEADER_SIZE..]);
    let payload_hash: [u8; 32] = hasher.finalize().into();

    let header = DomainHeader {
        magic: MAGIC_BYTES,
        format_version: CURRENT_FORMAT_VERSION,
        compiler_version: CURRENT_COMPILER_VERSION,
        schema_version: 1,
        domain_tag: TAG_ROUTES,
        revision,
        source_checksum,
        payload_size: payload_len as u64,
        payload_checksum: payload_hash,
    };

    let header_bytes = bincode::serialize(&header).map_err(|e| SyncError::Compile {
        domain: "routes".into(),
        reason: e.to_string(),
    })?;
    binary_output[..DOMAIN_HEADER_SIZE].copy_from_slice(&header_bytes);

    Ok(binary_output)
}

/// Reads and verifies a compiled routes binary artifact.
pub fn unpack_routes_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<RouteConfig>), SyncError> {
    if bytes.len() < DOMAIN_HEADER_SIZE {
        return Err(SyncError::Compile {
            domain: "routes".into(),
            reason: "Artifact smaller than header size".into(),
        });
    }

    let header: DomainHeader =
        bincode::deserialize(&bytes[..DOMAIN_HEADER_SIZE]).map_err(|e| SyncError::Compile {
            domain: "routes".into(),
            reason: format!("Corrupted header: {e}"),
        })?;

    if header.magic != MAGIC_BYTES {
        return Err(SyncError::Compile {
            domain: "routes".into(),
            reason: "Invalid magic bytes".into(),
        });
    }

    if header.domain_tag != TAG_ROUTES {
        return Err(SyncError::Compile {
            domain: "routes".into(),
            reason: "Domain tag mismatch".into(),
        });
    }

    let payload_bytes = &bytes[DOMAIN_HEADER_SIZE..];
    if payload_bytes.len() as u64 != header.payload_size {
        return Err(SyncError::Compile {
            domain: "routes".into(),
            reason: "Payload size mismatch".into(),
        });
    }

    let mut hasher = Sha256::new();
    hasher.update(payload_bytes);
    let actual_hash: [u8; 32] = hasher.finalize().into();
    if actual_hash != header.payload_checksum {
        return Err(SyncError::Compile {
            domain: "routes".into(),
            reason: "Payload checksum mismatch".into(),
        });
    }

    let routes: Vec<RouteConfig> =
        bincode::deserialize(payload_bytes).map_err(|e| SyncError::Compile {
            domain: "routes".into(),
            reason: format!("Failed to deserialize: {e}"),
        })?;

    Ok((header, routes))
}

// ============================================================================
// Phase 5: Atomic Persistence (Durable LKG)
// ============================================================================

/// Atomically persists routes canonical JSON and binary artifact to the LKG storage directory.
pub fn persist_routes(
    storage_dir: &Path,
    json_bytes: &[u8],
    bin_bytes: &[u8],
) -> Result<(), SyncError> {
    let json_path = storage_dir.join("config").join("routes.json");
    let bin_path = storage_dir.join("runtime").join("routes.bin");

    for (target, content) in [(&json_path, json_bytes), (&bin_path, bin_bytes)] {
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let file_name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(content)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, target)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_parse_valid_routes() {
        let json = r#"{
            "schema_version": 1,
            "routes": [
                {
                    "id": " api ",
                    "kind": "l7",
                    "listener": "https",
                    "match": {
                        "host": "api.example.com",
                        "path_prefix": "/api"
                    },
                    "upstream": " users "
                }
            ]
        }"#;

        let mut routes = parse_routes(json.as_bytes()).unwrap();
        assert_eq!(routes.len(), 1);
        validate_routes(&mut routes).unwrap();
        assert_eq!(routes[0].id, "api");
        assert_eq!(routes[0].upstream, "users");
    }

    #[test]
    fn test_invalid_path_prefix_fails() {
        let mut routes = vec![RouteConfig {
            id: "r1".into(),
            kind: "l7".into(),
            listener: "http".into(),
            match_rule: RouteMatch {
                path_prefix: Some("invalid_path".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "users".into(),
            session_affinity: None,
            plugins: vec![],
        }];

        assert!(matches!(
            validate_routes(&mut routes),
            Err(SyncError::Validation { .. })
        ));
    }

    #[test]
    fn test_invalid_kind_fails() {
        let mut routes = vec![RouteConfig {
            id: "r1".into(),
            kind: "invalid_kind".into(),
            listener: "http".into(),
            match_rule: RouteMatch {
                host: Some("example.com".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "users".into(),
            session_affinity: None,
            plugins: vec![],
        }];

        assert!(matches!(
            validate_routes(&mut routes),
            Err(SyncError::Validation { .. })
        ));
    }

    #[test]
    fn test_l7_without_match_fails() {
        let mut routes = vec![RouteConfig {
            id: "r1".into(),
            kind: "l7".into(),
            listener: "http".into(),
            match_rule: RouteMatch::default(),
            timeouts: Default::default(),
            upstream: "users".into(),
            session_affinity: None,
            plugins: vec![],
        }];

        assert!(matches!(
            validate_routes(&mut routes),
            Err(SyncError::Validation { .. })
        ));
    }

    #[test]
    fn test_route_binary_roundtrip() {
        let tmp = tempdir().unwrap();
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
            session_affinity: None,
            plugins: vec!["rate-limit".into()],
        }];

        let json_bytes = b"{\"routes\": []}";
        let binary =
            compile_routes_to_binary(&routes, 42, [0x22u8; 32]).expect("Should compile routes");

        let (header, restored) = unpack_routes_from_binary(&binary).expect("Should unpack routes");
        assert_eq!(header.revision, 42);
        assert_eq!(restored, routes);

        persist_routes(tmp.path(), json_bytes, &binary).expect("Should persist routes");
        assert!(tmp.path().join("config/routes.json").exists());
        assert!(tmp.path().join("runtime/routes.bin").exists());
    }

    #[test]
    fn test_parse_phased_and_flat_route_plugins() {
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

        let routes = parse_routes(phased_json).expect("phased and flat plugins must parse");
        assert_eq!(routes.len(), 2);
        assert_eq!(
            routes[0].plugins,
            vec!["jwt_auth", "rate_limit", "security_headers", "cors"]
        );
        assert_eq!(routes[1].plugins, vec!["jwt_auth", "rate_limit"]);
    }

    #[test]
    fn test_fault_injection_l7_protocol_compatibility() {
        use super::super::listener::{
            ListenerApplicationConfig, ListenerConfig, ListenerTransportConfig,
        };

        let listeners = vec![
            ListenerConfig {
                id: "grpc-in".into(),
                address: "0.0.0.0:50051".into(),
                transport: ListenerTransportConfig {
                    protocol: "tcp".into(),
                },
                application: ListenerApplicationConfig {
                    protocol: "grpc".into(),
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
            },
            ListenerConfig {
                id: "http-in".into(),
                address: "0.0.0.0:80".into(),
                transport: ListenerTransportConfig {
                    protocol: "tcp".into(),
                },
                application: ListenerApplicationConfig {
                    protocol: "http".into(),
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
            },
            ListenerConfig {
                id: "raw-in".into(),
                address: "0.0.0.0:9000".into(),
                transport: ListenerTransportConfig {
                    protocol: "tcp".into(),
                },
                application: ListenerApplicationConfig {
                    protocol: "raw".into(),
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
            },
        ];

        let plugins = vec![
            crate::post_sync::plugin::PluginConfig {
                id: "fi-edge".into(),
                kind: "fault_injection".into(),
                config: serde_json::json!({}),
            },
            crate::post_sync::plugin::PluginConfig {
                id: "cache-lookup-edge".into(),
                kind: "http_cache_lookup".into(),
                config: serde_json::json!({}),
            },
            crate::post_sync::plugin::PluginConfig {
                id: "cache-store-edge".into(),
                kind: "http_cache_store".into(),
                config: serde_json::json!({}),
            },
            crate::post_sync::plugin::PluginConfig {
                id: "resp-mut-edge".into(),
                kind: "response_header_mutation".into(),
                config: serde_json::json!({}),
            },
            crate::post_sync::plugin::PluginConfig {
                id: "term-edge".into(),
                kind: "request_termination".into(),
                config: serde_json::json!({}),
            },
            crate::post_sync::plugin::PluginConfig {
                id: "bg-metrics".into(),
                kind: "metrics_exporter".into(),
                config: serde_json::json!({}),
            },
        ];

        // 1. Valid: fi-edge (kind: fault_injection) on both gRPC and HTTP listeners
        let valid_l7_routes = vec![
            RouteConfig {
                id: "grpc-route".into(),
                kind: "l7".into(),
                listener: "grpc-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/order.v1.OrderService".into()),
                    protocol: Some("grpc".into()),
                    ..Default::default()
                },
                timeouts: Default::default(),
                upstream: "order-grpc".into(),
                session_affinity: None,
                plugins: vec!["fi-edge".into()],
            },
            RouteConfig {
                id: "http-route".into(),
                kind: "l7".into(),
                listener: "http-in".into(),
                match_rule: RouteMatch {
                    path_prefix: Some("/api/v1".into()),
                    ..Default::default()
                },
                timeouts: Default::default(),
                upstream: "web-backend".into(),
                session_affinity: None,
                plugins: vec!["fi-edge".into()],
            },
        ];
        assert!(validate_routes_with_plugins(&valid_l7_routes, &plugins, &listeners).is_ok());

        // 2. Invalid: fault_injection on a Raw L4 listener -> MUST FAIL!
        let invalid_raw_routes = vec![RouteConfig {
            id: "bad-raw-route".into(),
            kind: "l4".into(),
            listener: "raw-in".into(),
            match_rule: RouteMatch::default(),
            timeouts: Default::default(),
            upstream: "raw-backend".into(),
            session_affinity: None,
            plugins: vec!["fi-edge".into()],
        }];
        let err = validate_routes_with_plugins(&invalid_raw_routes, &plugins, &listeners);
        assert!(err.is_err());
        assert!(
            err.unwrap_err()
                .to_string()
                .contains("strictly restricted to 'l7'")
        );

        // 3. Invalid: http_cache_lookup, http_cache_store, response_header_mutation on a gRPC listener -> MUST FAIL!
        let invalid_cache_routes = vec![RouteConfig {
            id: "bad-grpc-cache-route".into(),
            kind: "l7".into(),
            listener: "grpc-in".into(),
            match_rule: RouteMatch {
                path_prefix: Some("/order.v1.OrderService".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "order-grpc".into(),
            session_affinity: None,
            plugins: vec![
                "cache-lookup-edge".into(),
                "cache-store-edge".into(),
                "resp-mut-edge".into(),
            ],
        }];
        let err3 = validate_routes_with_plugins(&invalid_cache_routes, &plugins, &listeners);
        assert!(err3.is_err());
        assert!(
            err3.unwrap_err()
                .to_string()
                .contains("strictly restricted to 'http'")
        );

        // 4. Invalid: request_termination on a gRPC listener -> MUST FAIL!
        let invalid_term_routes = vec![RouteConfig {
            id: "bad-grpc-term-route".into(),
            kind: "l7".into(),
            listener: "grpc-in".into(),
            match_rule: RouteMatch {
                path_prefix: Some("/order.v1.OrderService".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "order-grpc".into(),
            session_affinity: None,
            plugins: vec!["term-edge".into()],
        }];
        let err4 = validate_routes_with_plugins(&invalid_term_routes, &plugins, &listeners);
        assert!(err4.is_err());
        assert!(
            err4.unwrap_err()
                .to_string()
                .contains("strictly restricted to 'http'")
        );

        // 5. Invalid: attaching a background plugin to a route or referencing unknown plugin ID -> MUST FAIL!
        let bg_route = vec![RouteConfig {
            id: "bad-bg-route".into(),
            kind: "l7".into(),
            listener: "http-in".into(),
            match_rule: RouteMatch::default(),
            timeouts: Default::default(),
            upstream: "web-backend".into(),
            session_affinity: None,
            plugins: vec!["bg-metrics".into()],
        }];
        assert!(validate_routes_with_plugins(&bg_route, &plugins, &listeners).is_err());

        let unknown_route = vec![RouteConfig {
            id: "bad-unknown-plugin".into(),
            kind: "l7".into(),
            listener: "http-in".into(),
            match_rule: RouteMatch::default(),
            timeouts: Default::default(),
            upstream: "web-backend".into(),
            session_affinity: None,
            plugins: vec!["non-existent-id".into()],
        }];
        assert!(validate_routes_with_plugins(&unknown_route, &plugins, &listeners).is_err());
    }

    #[test]
    fn test_udp_session_affinity_validation() {
        // 1. Valid UDP route with token affinity
        let mut valid_udp = vec![RouteConfig {
            id: "game-route".into(),
            kind: "l4".into(),
            listener: "udp-game".into(),
            match_rule: RouteMatch {
                protocol: Some("udp".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "game-servers".into(),
            session_affinity: Some(SessionAffinityConfig::token(0, 8)),
            plugins: vec![],
        }];
        assert!(validate_routes(&mut valid_udp).is_ok());

        // 2. Reject session affinity on TCP route (MUST FAIL)
        let mut invalid_tcp = vec![RouteConfig {
            id: "tcp-route".into(),
            kind: "l4".into(),
            listener: "tcp-in".into(),
            match_rule: RouteMatch {
                protocol: Some("tcp".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "tcp-backend".into(),
            session_affinity: Some(SessionAffinityConfig::token(0, 8)),
            plugins: vec![],
        }];
        let err = validate_routes(&mut invalid_tcp);
        assert!(err.is_err());
        assert!(
            err.unwrap_err()
                .to_string()
                .contains("strictly supported for L4 UDP routes only")
        );

        // 3. Reject session affinity on L7 HTTP route (MUST FAIL)
        let mut invalid_l7 = vec![RouteConfig {
            id: "http-route".into(),
            kind: "l7".into(),
            listener: "http-in".into(),
            match_rule: RouteMatch {
                path_prefix: Some("/api".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "http-backend".into(),
            session_affinity: Some(SessionAffinityConfig::token(0, 8)),
            plugins: vec![],
        }];
        assert!(validate_routes(&mut invalid_l7).is_err());

        // 4. Reject invalid token length (0 or > 16)
        let mut invalid_len = vec![RouteConfig {
            id: "game-route-len".into(),
            kind: "l4".into(),
            listener: "udp-game".into(),
            match_rule: RouteMatch {
                protocol: Some("udp".into()),
                ..Default::default()
            },
            timeouts: Default::default(),
            upstream: "game-servers".into(),
            session_affinity: Some(SessionAffinityConfig::token(0, 32)),
            plugins: vec![],
        }];
        assert!(validate_routes(&mut invalid_len).is_err());
    }

    #[test]
    fn test_parse_session_affinity_json() {
        let json = br#"{
            "schema_version": 1,
            "routes": [
                {
                    "id": "game-udp",
                    "kind": "l4",
                    "listener": "game-in",
                    "match": { "protocol": "udp" },
                    "session_affinity": {
                        "type": "token",
                        "offset": 0,
                        "len": 8
                    },
                    "upstream": "game-servers"
                }
            ]
        }"#;

        let routes = parse_routes(json).expect("should parse session_affinity");
        assert_eq!(routes.len(), 1);
        assert_eq!(
            routes[0].session_affinity,
            Some(SessionAffinityConfig::token(0, 8))
        );
    }
}
