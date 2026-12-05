use std::net::SocketAddr;
use std::time::Duration;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, DiscoveryError>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiscoveryError {
    #[error("DNS resolution failed for '{host}': {reason}")]
    DnsResolutionFailed { host: String, reason: String },

    #[error("DNS resolution blocked by negative cache for '{host}' (NXDOMAIN)")]
    NegativeCacheHit { host: String },

    #[error("DNS name '{host}' does not exist (NXDOMAIN)")]
    NameNotFound {
        host: String,
        negative_ttl: Option<Duration>,
    },

    #[error("DNS server '{address}' unreachable: {reason}")]
    ServerUnreachable { address: SocketAddr, reason: String },

    #[error("Failed to resolve DNS server target '{target}': {reason}")]
    ServerTargetResolutionFailed { target: String, reason: String },

    #[error("Hosts file error at '{path}': {reason}")]
    HostsParsingFailed { path: String, reason: String },

    #[error("No DNS nameservers available for resolution")]
    EmptyServerList,
}
