use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub use super::DomainHeader;
use super::{compile_vlda_artifact, tls as tls_domain, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;

pub const CURRENT_COMPILER_VERSION: u32 = 1;
const TAG_UPSTREAMS: [u8; 8] = *b"UPSTREAM";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamsFile {
    pub schema_version: u32,
    pub upstreams: Vec<UpstreamConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamProtocolConfig {
    pub transport: String,
    pub application: String,
    pub streaming: velda_core::StreamingMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamConfig {
    pub id: String,
    pub mode: String,
    pub protocol: UpstreamProtocolConfig,
    pub target: Option<DnsTarget>,
    pub resolver: Option<ResolverConfig>,
    #[serde(default)]
    pub endpoints: Vec<EndpointConfig>,
    pub load_balancer: LoadBalancerConfig,
    pub timeouts: UpstreamTimeouts,
    #[serde(default)]
    pub health_check: Option<HealthCheckConfig>,
    #[serde(default)]
    pub tls: Option<UpstreamTlsConfig>,
    #[serde(default)]
    pub pool: Option<UpstreamPoolConfig>,
    #[serde(default)]
    pub buffer: Option<UpstreamBufferConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UpstreamBufferConfig {
    #[serde(default)]
    pub proxy_buffering: Option<bool>,
    #[serde(default)]
    pub proxy_buffer_size: Option<usize>,
    #[serde(default)]
    pub client_body_buffer_size: Option<usize>,
    #[serde(default)]
    pub max_body_size: Option<usize>,
    #[serde(default)]
    pub proxy_buffers_count: Option<usize>,
    #[serde(default)]
    pub proxy_buffers_size: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UpstreamPoolConfig {
    #[serde(default)]
    pub concurrency_shards: Option<usize>,
    #[serde(default)]
    pub max_idle_per_key: Option<usize>,
    #[serde(default)]
    pub max_concurrent_streams: Option<u32>,
    #[serde(default)]
    pub idle_timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_lifetime_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UpstreamTlsConfig {
    #[serde(default)]
    pub ca_pem: Option<String>,
    #[serde(default)]
    pub client_cert_pem: Option<String>,
    #[serde(default)]
    pub client_key_pem: Option<String>,
    #[serde(default)]
    pub versions: Vec<String>,
    #[serde(default)]
    pub alpn: Vec<String>,
    #[serde(default)]
    pub sni: Vec<String>,
    #[serde(default)]
    pub insecure_skip_verify: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCheckConfig {
    #[serde(default)]
    pub passive: Option<PassiveHealthConfig>,
    #[serde(default)]
    pub active: Option<ActiveHealthConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassiveHealthConfig {
    pub enabled: bool,
    pub max_consecutive_failures: u32,
    pub cooldown_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveHealthConfig {
    pub enabled: bool,
    pub interval_ms: u64,
    pub timeout_ms: u64,
    pub unhealthy_threshold: u32,
    pub healthy_threshold: u32,
    pub check_type: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub expected_statuses: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsTarget {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ResolverConfig {
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub nameservers: Vec<String>,
    #[serde(default)]
    pub refresh_interval_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointConfig {
    pub address: String,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadBalancerConfig {
    pub algorithm: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamTimeouts {
    pub connect_ms: u64,
    pub idle_ms: u64,
    #[serde(default)]
    pub request_ms: Option<u64>,
}

pub fn parse_upstreams(payload: &[u8]) -> Result<Vec<UpstreamConfig>, SyncError> {
    let file: UpstreamsFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "upstreams".into(),
            reason: e.to_string(),
        })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "upstreams".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file.upstreams)
}

pub fn validate_upstreams(upstreams: &mut [UpstreamConfig]) -> Result<(), SyncError> {
    validate_upstreams_internal(upstreams, velda_core::hardware::probe_rdma)
}

fn validate_upstreams_internal<F>(
    upstreams: &mut [UpstreamConfig],
    rdma_probe: F,
) -> Result<(), SyncError>
where
    F: Fn() -> velda_core::hardware::RdmaProfile,
{
    if upstreams.len() > velda_core::MAX_UPSTREAM_TARGETS {
        return Err(SyncError::Validation {
            domain: "upstreams".into(),
            reason: format!(
                "Upstream count {} exceeds maximum {}",
                upstreams.len(),
                velda_core::MAX_UPSTREAM_TARGETS
            ),
        });
    }
    let mut seen_ids = HashSet::with_capacity(upstreams.len());
    let mut host_rdma_profile: Option<velda_core::hardware::RdmaProfile> = None;

    for upstream in upstreams {
        trim_in_place(&mut upstream.id);
        trim_in_place(&mut upstream.mode);
        upstream.mode.make_ascii_lowercase();
        trim_in_place(&mut upstream.load_balancer.algorithm);
        upstream.load_balancer.algorithm.make_ascii_lowercase();

        if upstream.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: "Upstream ID cannot be empty".into(),
            });
        }

        if !seen_ids.insert(upstream.id.as_str()) {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!("Duplicate upstream ID '{}'", upstream.id),
            });
        }

        if upstream.load_balancer.algorithm.is_empty() {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': load_balancer algorithm cannot be empty",
                    upstream.id
                ),
            });
        }

        let is_valid_algo = matches!(
            upstream.load_balancer.algorithm.as_str(),
            "round_robin"
                | "least_connections"
                | "least_conn"
                | "random"
                | "ip_hash"
                | "hash"
                | "weighted_round_robin"
                | "wrr"
                | "p2c"
                | "power_of_two_choices"
        );
        if !is_valid_algo {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': unsupported load_balancer algorithm '{}'; must be 'round_robin', 'least_connections', 'random', 'ip_hash', 'weighted_round_robin', or 'p2c'",
                    upstream.id, upstream.load_balancer.algorithm
                ),
            });
        }

        match upstream.mode.as_str() {
            "dns" => {
                let Some(target) = &upstream.target else {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}' is mode 'dns' but missing required target",
                            upstream.id
                        ),
                    });
                };
                if target.host.trim().is_empty() || target.port == 0 {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}' DNS target must specify valid host and non-zero port",
                            upstream.id
                        ),
                    });
                }
            }
            "endpoints" => {
                if upstream.endpoints.is_empty() {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}' must specify at least one endpoint in 'endpoints' mode",
                            upstream.id
                        ),
                    });
                }
                for ep in &upstream.endpoints {
                    if ep.address.trim().is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}' has an endpoint with empty address",
                                upstream.id
                            ),
                        });
                    }
                    if ep.weight == 0 {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}' endpoint '{}' weight must be greater than 0",
                                upstream.id, ep.address
                            ),
                        });
                    }
                }
            }
            other => {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}' has unsupported mode '{other}' (must be 'dns' or 'endpoints')",
                        upstream.id
                    ),
                });
            }
        }

        trim_in_place(&mut upstream.protocol.transport);
        trim_in_place(&mut upstream.protocol.application);
        upstream.protocol.transport.make_ascii_lowercase();
        upstream.protocol.application.make_ascii_lowercase();

        if !matches!(
            upstream.protocol.transport.as_str(),
            "tcp" | "udp" | "quic" | "rdma"
        ) {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': unsupported protocol transport '{}'; must be 'tcp', 'udp', 'quic', or 'rdma'",
                    upstream.id, upstream.protocol.transport
                ),
            });
        }

        if !matches!(
            upstream.protocol.application.as_str(),
            "raw" | "http1" | "http2" | "http3" | "grpc"
        ) {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': unsupported protocol application '{}'; must be 'raw', 'http1', 'http2', 'http3', or 'grpc'",
                    upstream.id, upstream.protocol.application
                ),
            });
        }

        if upstream.protocol.application == "raw"
            && upstream.protocol.streaming.is_streaming_enabled()
        {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}' has streaming mode '{}' enabled, but protocol 'raw' does not support L7 streaming; must be 'disable'",
                    upstream.id,
                    upstream.protocol.streaming.as_str()
                ),
            });
        }

        match upstream.protocol.application.as_str() {
            "http1" | "http2"
                if !matches!(upstream.protocol.transport.as_str(), "tcp" | "rdma") =>
            {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}': '{}' requires 'tcp' or 'rdma' transport, found '{}'",
                        upstream.id, upstream.protocol.application, upstream.protocol.transport
                    ),
                });
            }
            "http3" if !matches!(upstream.protocol.transport.as_str(), "quic" | "udp") => {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}': HTTP/3 requires 'quic' or 'udp' transport, found '{}'",
                        upstream.id, upstream.protocol.transport
                    ),
                });
            }
            "grpc"
                if !matches!(
                    upstream.protocol.transport.as_str(),
                    "tcp" | "quic" | "rdma"
                ) =>
            {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}': gRPC requires 'tcp', 'quic', or 'rdma' transport, found '{}'",
                        upstream.id, upstream.protocol.transport
                    ),
                });
            }
            "raw" if !matches!(upstream.protocol.transport.as_str(), "tcp" | "udp" | "rdma") => {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}': raw application requires 'tcp', 'udp', or 'rdma' transport, found '{}'",
                        upstream.id, upstream.protocol.transport
                    ),
                });
            }
            _ => {}
        }

        if upstream.protocol.transport == "rdma" {
            let profile = host_rdma_profile.get_or_insert_with(&rdma_probe);
            if !profile.is_available {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!(
                        "Upstream '{}': transport 'rdma' requested, but host gateway lacks active RDMA hardware ({})",
                        upstream.id, profile.reason
                    ),
                });
            }
        }

        if upstream.timeouts.connect_ms == 0 {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': 'timeouts.connect_ms' is mandatory and must be > 0 (zero silent fallback)",
                    upstream.id
                ),
            });
        }
        if upstream.timeouts.idle_ms == 0 {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': 'timeouts.idle_ms' is mandatory and must be > 0 (zero silent fallback)",
                    upstream.id
                ),
            });
        }
        if upstream.timeouts.request_ms == Some(0) {
            return Err(SyncError::Validation {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}': 'timeouts.request_ms' must be > 0 if specified",
                    upstream.id
                ),
            });
        }

        if let Some(ref pool) = upstream.pool {
            for (field, val) in [
                ("pool.concurrency_shards", pool.concurrency_shards),
                ("pool.max_idle_per_key", pool.max_idle_per_key),
                (
                    "pool.max_concurrent_streams",
                    pool.max_concurrent_streams.map(|v| v as usize),
                ),
                (
                    "pool.idle_timeout_ms",
                    pool.idle_timeout_ms.map(|v| v as usize),
                ),
                (
                    "pool.max_lifetime_ms",
                    pool.max_lifetime_ms.map(|v| v as usize),
                ),
            ] {
                if val == Some(0) {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': '{field}' must be > 0 if specified",
                            upstream.id
                        ),
                    });
                }
            }
        }

        if let Some(ref buf) = upstream.buffer {
            for (field, val) in [
                ("buffer.proxy_buffer_size", buf.proxy_buffer_size),
                (
                    "buffer.client_body_buffer_size",
                    buf.client_body_buffer_size,
                ),
                ("buffer.max_body_size", buf.max_body_size),
                ("buffer.proxy_buffers_count", buf.proxy_buffers_count),
                ("buffer.proxy_buffers_size", buf.proxy_buffers_size),
            ] {
                if val == Some(0) {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': '{field}' must be > 0 if specified",
                            upstream.id
                        ),
                    });
                }
            }
        }

        if let Some(ref mut hc) = upstream.health_check {
            if let Some(ref passive) = hc.passive
                && passive.enabled
            {
                if passive.max_consecutive_failures == 0 {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': 'health_check.passive.max_consecutive_failures' must be > 0",
                            upstream.id
                        ),
                    });
                }
                if passive.cooldown_ms == 0 {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': 'health_check.passive.cooldown_ms' must be > 0",
                            upstream.id
                        ),
                    });
                }
            }

            if let Some(ref mut active) = hc.active {
                trim_in_place(&mut active.check_type);
                active.check_type.make_ascii_lowercase();

                if active.enabled {
                    for (field, is_zero) in [
                        ("health_check.active.interval_ms", active.interval_ms == 0),
                        ("health_check.active.timeout_ms", active.timeout_ms == 0),
                        (
                            "health_check.active.unhealthy_threshold",
                            active.unhealthy_threshold == 0,
                        ),
                        (
                            "health_check.active.healthy_threshold",
                            active.healthy_threshold == 0,
                        ),
                    ] {
                        if is_zero {
                            return Err(SyncError::Validation {
                                domain: "upstreams".into(),
                                reason: format!(
                                    "Upstream '{}': '{field}' must be > 0",
                                    upstream.id
                                ),
                            });
                        }
                    }

                    if !matches!(active.check_type.as_str(), "http" | "tcp") {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': unsupported health_check active check_type '{}'; must be 'http' or 'tcp'",
                                upstream.id, active.check_type
                            ),
                        });
                    }
                }

                if active.enabled && active.check_type == "http" {
                    let Some(path) = active.path.as_mut() else {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': 'health_check.active.path' is mandatory for 'http' check (zero silent fallback)",
                                upstream.id
                            ),
                        });
                    };
                    trim_in_place(path);
                    if path.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': 'health_check.active.path' cannot be empty for 'http' check",
                                upstream.id
                            ),
                        });
                    }
                    if !path.starts_with('/') {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': 'health_check.active.path' must start with '/'",
                                upstream.id
                            ),
                        });
                    }
                    if active.expected_statuses.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': 'health_check.active.expected_statuses' is mandatory for 'http' check and cannot be empty (zero silent fallback)",
                                upstream.id
                            ),
                        });
                    }
                }
            }
        }

        if let Some(ref mut tls) = upstream.tls {
            if let Some(ref mut ca) = tls.ca_pem {
                trim_in_place(ca);
            }
            if let Some(ref mut cert) = tls.client_cert_pem {
                trim_in_place(cert);
            }
            if let Some(ref mut key) = tls.client_key_pem {
                trim_in_place(key);
            }

            if let Some(ca) = &tls.ca_pem
                && !ca.is_empty()
            {
                tls_domain::validate_ca_bundle_pem(ca)?;
            }

            match (&tls.client_cert_pem, &tls.client_key_pem) {
                (Some(cert), Some(key)) => {
                    if cert.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': client_cert_pem cannot be empty when specified",
                                upstream.id
                            ),
                        });
                    }
                    if key.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': client_key_pem cannot be empty when specified",
                                upstream.id
                            ),
                        });
                    }
                    let _ = tls_domain::extract_cert_snis(cert)?;
                    tls_domain::validate_private_key_pem(key)?;
                }
                (Some(_), None) => {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': specified client_cert_pem without client_key_pem",
                            upstream.id
                        ),
                    });
                }
                (None, Some(_)) => {
                    return Err(SyncError::Validation {
                        domain: "upstreams".into(),
                        reason: format!(
                            "Upstream '{}': specified client_key_pem without client_cert_pem",
                            upstream.id
                        ),
                    });
                }
                (None, None) => {}
            }

            let snis =
                extract_upstream_snis(&upstream.id, &upstream.mode, upstream.target.as_ref(), tls)?;
            if snis.is_empty() {
                return Err(SyncError::Validation {
                    domain: "upstreams".into(),
                    reason: format!("Upstream '{}': TLS SNI list cannot be empty", upstream.id),
                });
            }
            tls.sni = snis;

            if tls.versions.is_empty() {
                tls.versions = vec!["tls1.2".into(), "tls1.3".into()];
            } else {
                for v in &mut tls.versions {
                    trim_in_place(v);
                    v.make_ascii_lowercase();
                    if !tls_domain::is_supported_tls_version(v) {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': Unsupported TLS version '{v}'; must be tls1.2 or tls1.3",
                                upstream.id
                            ),
                        });
                    }
                }
            }

            if tls.alpn.is_empty() {
                tls.alpn = vec!["h2".into(), "http/1.1".into()];
            } else {
                for alpn in &mut tls.alpn {
                    trim_in_place(alpn);
                    alpn.make_ascii_lowercase();
                    if alpn.is_empty() {
                        return Err(SyncError::Validation {
                            domain: "upstreams".into(),
                            reason: format!(
                                "Upstream '{}': ALPN entry cannot be empty",
                                upstream.id
                            ),
                        });
                    }
                }
            }
        }
    }

    Ok(())
}

fn extract_upstream_snis(
    id: &str,
    mode: &str,
    target: Option<&DnsTarget>,
    tls: &UpstreamTlsConfig,
) -> Result<Vec<String>, SyncError> {
    if !tls.sni.is_empty() {
        let explicit: Vec<String> = tls
            .sni
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if !explicit.is_empty() {
            return Ok(explicit);
        }
    }

    if let Some(ca) = &tls.ca_pem
        && !ca.trim().is_empty()
        && let Ok(snis) = tls_domain::extract_cert_snis(ca)
        && !snis.is_empty()
    {
        return Ok(snis);
    }

    if let Some(client_cert) = &tls.client_cert_pem
        && !client_cert.trim().is_empty()
        && let Ok(snis) = tls_domain::extract_cert_snis(client_cert)
        && !snis.is_empty()
    {
        return Ok(snis);
    }

    if mode == "dns"
        && let Some(target) = target
        && !target.host.trim().is_empty()
    {
        let h = target.host.trim().to_ascii_lowercase();
        return Ok(vec![h]);
    }

    Err(SyncError::Validation {
        domain: "upstreams".into(),
        reason: format!(
            "Upstream '{id}' has TLS enabled but failed to extract SNI (no SAN/CN in ca_pem/client_cert_pem and no valid DNS target host)"
        ),
    })
}

fn validate_upstream_tls_snis(upstreams: &[UpstreamConfig]) -> Result<(), SyncError> {
    for upstream in upstreams {
        let Some(tls) = &upstream.tls else {
            continue;
        };
        if tls.sni.is_empty() {
            return Err(SyncError::Compile {
                domain: "upstreams".into(),
                reason: format!(
                    "Upstream '{}' has TLS enabled but empty SNI list",
                    upstream.id
                ),
            });
        }
        for sni in &tls.sni {
            if sni.trim().is_empty() {
                return Err(SyncError::Compile {
                    domain: "upstreams".into(),
                    reason: format!("Upstream '{}' contains an empty SNI entry", upstream.id),
                });
            }
        }
    }
    Ok(())
}

pub fn compile_upstreams_to_binary(
    upstreams: &[UpstreamConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    validate_upstream_tls_snis(upstreams)?;
    compile_vlda_artifact(
        "upstreams",
        TAG_UPSTREAMS,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        upstreams.len().saturating_mul(192),
        upstreams,
    )
}

pub fn unpack_upstreams_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<UpstreamConfig>), SyncError> {
    let (header, upstreams): (DomainHeader, Vec<UpstreamConfig>) = unpack_vlda_artifact(
        "upstreams",
        TAG_UPSTREAMS,
        Some(CURRENT_COMPILER_VERSION),
        bytes,
    )?;
    validate_upstream_tls_snis(&upstreams)?;
    Ok((header, upstreams))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn mock_upstream_config(id: &str) -> UpstreamConfig {
        UpstreamConfig {
            id: id.into(),
            mode: "endpoints".into(),
            protocol: UpstreamProtocolConfig {
                transport: "tcp".into(),
                application: "http1".into(),
                streaming: velda_core::StreamingMode::DISABLED,
            },
            target: None,
            resolver: None,
            endpoints: vec![EndpointConfig {
                address: "127.0.0.1:8080".into(),
                weight: 1,
            }],
            load_balancer: LoadBalancerConfig {
                algorithm: "round_robin".into(),
            },
            timeouts: UpstreamTimeouts {
                connect_ms: 500,
                request_ms: None,
                idle_ms: 30000,
            },
            health_check: None,
            tls: None,
            pool: None,
            buffer: None,
        }
    }

    #[test]
    fn parse_and_validate() {
        let json = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": " users ",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 2 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 }
            }]
        }"#;

        let mut upstreams = parse_upstreams(json.as_bytes()).unwrap();
        assert_eq!(upstreams.len(), 1);
        validate_upstreams(&mut upstreams).unwrap();
        assert_eq!(upstreams[0].id, "users");
        assert_eq!(upstreams[0].load_balancer.algorithm, "round_robin");
    }

    #[test]
    fn reject_invalid_upstreams() {
        let mut u_zero_weight = mock_upstream_config("u1");
        u_zero_weight.endpoints[0].weight = 0;

        let mut u_bad_lb = mock_upstream_config("u2");
        u_bad_lb.load_balancer.algorithm = "magic_balance".into();

        let mut u_dns_no_target = mock_upstream_config("u3");
        u_dns_no_target.mode = "dns".into();

        let mut u_zero_idle = mock_upstream_config("u4");
        u_zero_idle.timeouts.idle_ms = 0;

        let mut u_zero_connect = mock_upstream_config("u4_conn");
        u_zero_connect.timeouts.connect_ms = 0;

        let mut u_bad_proto = mock_upstream_config("u5");
        u_bad_proto.protocol.transport = "invalid_transport".into();

        let mut u_generic_http = mock_upstream_config("bad_http");
        u_generic_http.protocol.application = "http".into();

        for bad in [
            u_zero_weight,
            u_bad_lb,
            u_dns_no_target,
            u_zero_idle,
            u_zero_connect,
            u_bad_proto,
            u_generic_http,
        ] {
            assert!(validate_upstreams(&mut [bad]).is_err());
        }
    }

    #[test]
    fn binary_roundtrip() {
        let upstreams = vec![mock_upstream_config("users")];
        let binary = compile_upstreams_to_binary(&upstreams, 12, [0x33u8; 32]).unwrap();

        let (header, restored) = unpack_upstreams_from_binary(&binary).unwrap();
        assert_eq!(header.revision, 12);
        assert_eq!(restored, upstreams);
    }

    #[test]
    fn health_check() {
        let json = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": "users",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "health_check": {
                    "passive": { "enabled": true, "max_consecutive_failures": 3, "cooldown_ms": 5000 },
                    "active": {
                        "enabled": true, "interval_ms": 2000, "timeout_ms": 500,
                        "unhealthy_threshold": 2, "healthy_threshold": 1,
                        "check_type": "http", "path": "/healthz", "expected_statuses": [200, 204]
                    }
                }
            }]
        }"#;

        let mut upstreams = parse_upstreams(json.as_bytes()).unwrap();
        validate_upstreams(&mut upstreams).unwrap();
        let hc = upstreams[0].health_check.as_ref().unwrap();
        assert_eq!(hc.passive.as_ref().unwrap().cooldown_ms, 5000);
        assert_eq!(
            hc.active.as_ref().unwrap().path.as_deref(),
            Some("/healthz")
        );

        let missing_cooldown = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": "u_hc_fail",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "raw", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "health_check": { "passive": { "enabled": true, "max_consecutive_failures": 3 } }
            }]
        }"#;
        assert!(parse_upstreams(missing_cooldown.as_bytes()).is_err());

        let missing_path = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": "u_hc_no_path",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "health_check": {
                    "active": {
                        "enabled": true, "interval_ms": 1000, "timeout_ms": 500,
                        "unhealthy_threshold": 3, "healthy_threshold": 2,
                        "check_type": "http", "expected_statuses": [200]
                    }
                }
            }]
        }"#;
        let mut upstreams = parse_upstreams(missing_path.as_bytes()).unwrap();
        assert!(
            validate_upstreams(&mut upstreams)
                .unwrap_err()
                .to_string()
                .contains("health_check.active.path")
        );
    }

    #[test]
    fn pool_config() {
        let json = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": "u_pool",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http2", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "pool": {
                    "concurrency_shards": 8,
                    "max_idle_per_key": 64,
                    "max_concurrent_streams": 200,
                    "idle_timeout_ms": 45000,
                    "max_lifetime_ms": 1800000
                }
            }]
        }"#;

        let mut upstreams = parse_upstreams(json.as_bytes()).unwrap();
        validate_upstreams(&mut upstreams).unwrap();
        let pool = upstreams[0].pool.as_ref().unwrap();
        assert_eq!(pool.concurrency_shards, Some(8));
        assert_eq!(pool.max_idle_per_key, Some(64));
        assert_eq!(pool.max_concurrent_streams, Some(200));
        assert_eq!(pool.idle_timeout_ms, Some(45000));
        assert_eq!(pool.max_lifetime_ms, Some(1800000));

        let bin = compile_upstreams_to_binary(&upstreams, 1, [0u8; 32]).unwrap();
        let (_, unpacked) = unpack_upstreams_from_binary(&bin).unwrap();
        assert_eq!(unpacked, upstreams);

        let zero_shards = r#"{
            "schema_version": 1,
            "upstreams": [{
                "id": "u_zero_shards",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http2", "streaming": [] },
                "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "pool": { "concurrency_shards": 0 }
            }]
        }"#;
        let mut u_zero = parse_upstreams(zero_shards.as_bytes()).unwrap();
        assert!(validate_upstreams(&mut u_zero).is_err());
    }

    #[test]
    fn mandatory_fields() {
        for raw in [
            r#"{ "schema_version": 1, "upstreams": [{ "id": "u", "mode": "endpoints", "protocol": { "transport": "tcp", "application": "raw", "streaming": [] }, "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }], "load_balancer": { "algorithm": "round_robin" } }] }"#,
            r#"{ "schema_version": 1, "upstreams": [{ "id": "u", "mode": "endpoints", "protocol": { "transport": "tcp", "application": "raw", "streaming": [] }, "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }], "load_balancer": { "algorithm": "round_robin" }, "timeouts": { "idle_ms": 30000 } }] }"#,
            r#"{ "schema_version": 1, "upstreams": [{ "id": "u", "mode": "endpoints", "protocol": { "transport": "tcp", "application": "raw", "streaming": [] }, "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }], "load_balancer": { "algorithm": "round_robin" }, "timeouts": { "connect_ms": 500 } }] }"#,
            r#"{ "schema_version": 1, "upstreams": [{ "id": "u", "mode": "endpoints", "protocol": { "transport": "tcp", "application": "raw" }, "endpoints": [{ "address": "127.0.0.1:8080", "weight": 1 }], "load_balancer": { "algorithm": "round_robin" }, "timeouts": { "connect_ms": 500, "idle_ms": 30000 } }] }"#,
        ] {
            assert!(parse_upstreams(raw.as_bytes()).is_err());
        }
    }

    #[test]
    fn tls_sni_extraction() {
        let certified_key =
            rcgen::generate_simple_self_signed(vec!["backend.internal.svc".into()]).unwrap();
        let json = serde_json::json!({
            "schema_version": 1,
            "upstreams": [{
                "id": "secure_upstream",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                "endpoints": [{ "address": "10.0.0.1:8443", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "tls": { "ca_pem": certified_key.cert.pem(), "versions": ["tls1.3"], "alpn": ["h2"] }
            }]
        });

        let mut upstreams = parse_upstreams(&serde_json::to_vec(&json).unwrap()).unwrap();
        assert!(upstreams[0].tls.as_ref().unwrap().sni.is_empty());
        validate_upstreams(&mut upstreams).unwrap();
        assert_eq!(
            upstreams[0].tls.as_ref().unwrap().sni,
            vec!["backend.internal.svc"]
        );

        let bin = compile_upstreams_to_binary(&upstreams, 1, [0u8; 32]).unwrap();
        let (_, unpacked) = unpack_upstreams_from_binary(&bin).unwrap();
        assert_eq!(
            unpacked[0].tls.as_ref().unwrap().sni,
            vec!["backend.internal.svc"]
        );

        let insecure = serde_json::json!({
            "schema_version": 1,
            "upstreams": [{
                "id": "insecure_upstream",
                "mode": "endpoints",
                "protocol": { "transport": "tcp", "application": "http1", "streaming": [] },
                "endpoints": [{ "address": "10.0.0.1:8443", "weight": 1 }],
                "load_balancer": { "algorithm": "round_robin" },
                "timeouts": { "connect_ms": 500, "idle_ms": 30000 },
                "tls": { "sni": ["insecure.internal"], "insecure_skip_verify": true, "versions": ["tls1.3"], "alpn": ["h2"] }
            }]
        });
        let mut upstreams = parse_upstreams(&serde_json::to_vec(&insecure).unwrap()).unwrap();
        validate_upstreams(&mut upstreams).unwrap();
        let bin = compile_upstreams_to_binary(&upstreams, 1, [0u8; 32]).unwrap();
        let (_, unpacked) = unpack_upstreams_from_binary(&bin).unwrap();
        assert!(unpacked[0].tls.as_ref().unwrap().insecure_skip_verify);
        assert_eq!(
            unpacked[0].tls.as_ref().unwrap().sni,
            vec!["insecure.internal"]
        );
    }

    #[test]
    fn streaming_validation() {
        let mut invalid_raw = mock_upstream_config("raw-stream");
        invalid_raw.protocol.application = "raw".into();
        invalid_raw.protocol.streaming = velda_core::StreamingMode::SERVER;
        assert!(
            validate_upstreams(&mut [invalid_raw])
                .unwrap_err()
                .to_string()
                .contains("does not support L7 streaming")
        );

        let mut valid_h2 = mock_upstream_config("h2-stream");
        valid_h2.protocol.application = "http2".into();
        valid_h2.protocol.streaming = velda_core::StreamingMode::SERVER;
        assert!(validate_upstreams(&mut [valid_h2]).is_ok());
    }

    #[test]
    fn rdma_admission() {
        let active_profile = velda_core::hardware::RdmaProfile {
            is_available: true,
            transport: velda_core::hardware::RdmaTransportType::RoceV2,
            vendor: velda_core::hardware::RdmaVendor::Mellanox,
            device_count: 1,
            active_ports: 1,
            numa_node: 0,
            max_rate_gbps: 100,
            reason: "RoCE v2 active",
        };

        let mut u_raw = mock_upstream_config("rdma-raw");
        u_raw.protocol.transport = "rdma".into();
        u_raw.protocol.application = "raw".into();

        let host_has_rdma = velda_core::hardware::probe_rdma().is_available;
        let res = validate_upstreams(&mut [u_raw.clone()]);
        if host_has_rdma {
            assert!(res.is_ok());
        } else {
            assert!(
                res.unwrap_err()
                    .to_string()
                    .contains("lacks active RDMA hardware")
            );
        }

        let mut u_grpc = mock_upstream_config("rdma-grpc");
        u_grpc.protocol.transport = "rdma".into();
        u_grpc.protocol.application = "grpc".into();
        let err = validate_upstreams_internal(&mut [u_grpc.clone()], || {
            velda_core::hardware::RdmaProfile::none("simulated unequipped hardware")
        })
        .unwrap_err();
        assert!(err.to_string().contains("simulated unequipped hardware"));

        assert!(
            validate_upstreams_internal(&mut [u_raw.clone(), u_grpc], || active_profile).is_ok()
        );

        let mut u_http1_rdma = mock_upstream_config("rdma-http1");
        u_http1_rdma.protocol.transport = "rdma".into();
        u_http1_rdma.protocol.application = "http1".into();
        let mut u_http2_rdma = mock_upstream_config("rdma-http2");
        u_http2_rdma.protocol.transport = "rdma".into();
        u_http2_rdma.protocol.application = "http2".into();
        assert!(
            validate_upstreams_internal(&mut [u_http1_rdma, u_http2_rdma], || active_profile)
                .is_ok()
        );

        let mut u_http_udp = mock_upstream_config("udp-http1");
        u_http_udp.protocol.transport = "udp".into();
        u_http_udp.protocol.application = "http1".into();
        assert!(
            validate_upstreams_internal(&mut [u_http_udp], || active_profile)
                .unwrap_err()
                .to_string()
                .contains("'http1' requires 'tcp' or 'rdma' transport, found 'udp'")
        );

        let test_dir = tempdir().unwrap();
        let dev_dir = test_dir.path().join("mlx5_0");
        let port_dir = dev_dir.join("ports/1");
        let gid_dir = port_dir.join("gid_attrs/types");
        std::fs::create_dir_all(&gid_dir).unwrap();
        std::fs::create_dir_all(dev_dir.join("device")).unwrap();
        std::fs::write(dev_dir.join("device/vendor"), "0x15b3\n").unwrap();
        std::fs::write(dev_dir.join("device/numa_node"), "0\n").unwrap();
        std::fs::write(dev_dir.join("node_type"), "1: CA\n").unwrap();
        std::fs::write(port_dir.join("state"), "4: ACTIVE\n").unwrap();
        std::fs::write(port_dir.join("link_layer"), "Ethernet\n").unwrap();
        std::fs::write(port_dir.join("rate"), "100 Gb/sec (4X EDR)\n").unwrap();
        std::fs::write(gid_dir.join("0"), "RoCE v2\n").unwrap();

        assert!(
            validate_upstreams_internal(&mut [u_raw], || {
                velda_core::hardware::rdma::probe_rdma_from(test_dir.path())
            })
            .is_ok()
        );
    }
}
