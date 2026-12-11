use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use velda_container::{
    ContainerFailMode, ContainerLimits, DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES, DEFAULT_FUEL_LIMIT,
    DEFAULT_HEAP_BYTES, DEFAULT_LOG_BYTES, DEFAULT_RODATA_BYTES, DEFAULT_STACK_BYTES,
    MAX_BODY_CLONE_BYTES, MAX_ETP_BINDINGS, MAX_ETP_CALLS, MAX_FUEL_LIMIT, MIN_FUEL_LIMIT,
};

pub use super::DomainHeader;
use super::{compile_vlda_artifact, trim_in_place, unpack_vlda_artifact};
use crate::SyncError;

pub const CURRENT_COMPILER_VERSION: u32 = 2;
const TAG_CONTAINERS: [u8; 8] = *b"CONTAIN\0";

pub const DEFAULT_MAX_REQUEST_BODY_BYTES: u32 = 64 * 1024;
pub const DEFAULT_SLICE_FUEL: u64 = 50_000;
pub const DEFAULT_MAX_CONCURRENCY_PER_CORE: u16 = 8;
pub const MAX_CONCURRENCY_PER_CORE: u16 = 64;
pub const DEFAULT_IDLE_TTL_MS: u64 = 60_000;
pub const MAX_ENV_COUNT: usize = 64;
pub const MAX_ENV_KEY_BYTES: usize = 128;
pub const MAX_ENV_VAL_BYTES: usize = 8192;

const fn default_fail_mode() -> ContainerFailMode {
    ContainerFailMode::FailClosed
}
const fn default_max_request_body_bytes() -> u32 {
    DEFAULT_MAX_REQUEST_BODY_BYTES
}
const fn default_rodata_bytes() -> u32 {
    DEFAULT_RODATA_BYTES
}
const fn default_stack_bytes() -> u32 {
    DEFAULT_STACK_BYTES
}
const fn default_heap_bytes() -> u32 {
    DEFAULT_HEAP_BYTES
}
const fn default_log_bytes() -> u32 {
    DEFAULT_LOG_BYTES
}
const fn default_call_depth() -> u16 {
    DEFAULT_CALL_DEPTH
}
const fn default_fuel() -> u64 {
    DEFAULT_FUEL_LIMIT
}
const fn default_slice_fuel() -> u64 {
    DEFAULT_SLICE_FUEL
}
const fn default_max_concurrency() -> u16 {
    DEFAULT_MAX_CONCURRENCY_PER_CORE
}
const fn default_idle_ttl_ms() -> u64 {
    DEFAULT_IDLE_TTL_MS
}
const fn default_code_bytes() -> u32 {
    DEFAULT_CODE_BYTES
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainersFile {
    pub schema_version: u32,
    #[serde(default)]
    pub containers: Vec<ContainerSyncConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSyncConfig {
    pub id: String,
    pub artifact_sha256: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub etps: Vec<String>,
    #[serde(default = "default_fail_mode")]
    pub fail_mode: ContainerFailMode,
    #[serde(default = "default_max_request_body_bytes")]
    pub max_request_body_bytes: u32,
    #[serde(default = "default_rodata_bytes")]
    pub max_rodata_bytes: u32,
    #[serde(default = "default_stack_bytes")]
    pub max_stack_bytes: u32,
    #[serde(default = "default_heap_bytes")]
    pub max_heap_bytes: u32,
    #[serde(default = "default_log_bytes")]
    pub max_log_bytes: u32,
    #[serde(default = "default_call_depth")]
    pub max_call_depth: u16,
    #[serde(default = "default_fuel")]
    pub max_fuel: u64,
    #[serde(default = "default_slice_fuel")]
    pub slice_fuel: u64,
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency_per_core: u16,
    #[serde(default = "default_idle_ttl_ms")]
    pub idle_ttl_ms: u64,
    #[serde(default = "default_code_bytes")]
    pub max_code_bytes: u32,
    #[serde(default)]
    pub max_etp_calls: u32,
}

impl ContainerSyncConfig {
    #[inline]
    pub const fn container_limits(&self) -> ContainerLimits {
        ContainerLimits {
            max_rodata_bytes: self.max_rodata_bytes,
            max_stack_bytes: self.max_stack_bytes,
            max_heap_bytes: self.max_heap_bytes,
            max_log_bytes: self.max_log_bytes,
            max_call_depth: self.max_call_depth,
            max_fuel: self.max_fuel,
            max_code_bytes: self.max_code_bytes,
            max_etp_calls: self.max_etp_calls,
        }
    }
}

pub fn parse_containers(payload: &[u8]) -> Result<Vec<ContainerSyncConfig>, SyncError> {
    let file: ContainersFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "containers".into(),
            reason: e.to_string(),
        })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "containers".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file.containers)
}

pub fn validate_containers(containers: &mut [ContainerSyncConfig]) -> Result<(), SyncError> {
    if containers.len() > velda_core::MAX_CONTAINER_TARGETS {
        return Err(SyncError::Validation {
            domain: "containers".into(),
            reason: format!(
                "Container count {} exceeds maximum {}",
                containers.len(),
                velda_core::MAX_CONTAINER_TARGETS
            ),
        });
    }

    let mut seen_ids = HashSet::with_capacity(containers.len());
    for c in containers {
        trim_in_place(&mut c.id);
        trim_in_place(&mut c.artifact_sha256);
        c.artifact_sha256.make_ascii_lowercase();

        if c.id.is_empty() {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: "Container ID cannot be empty".into(),
            });
        }
        if !seen_ids.insert(c.id.as_str()) {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!("Duplicate container ID '{}'", c.id),
            });
        }
        if !velda_plugin::custom::is_valid_sha256_hex(&c.artifact_sha256) {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' artifact_sha256 must be 64 lowercase hex characters",
                    c.id
                ),
            });
        }
        if c.max_request_body_bytes > MAX_BODY_CLONE_BYTES {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' max_request_body_bytes {} exceeds {}",
                    c.id, c.max_request_body_bytes, MAX_BODY_CLONE_BYTES
                ),
            });
        }
        c.container_limits()
            .validate()
            .map_err(|e| SyncError::Validation {
                domain: "containers".into(),
                reason: format!("Container '{}' {e}", c.id),
            })?;
        if c.env.len() > MAX_ENV_COUNT {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' exceeds max env count ({MAX_ENV_COUNT})",
                    c.id
                ),
            });
        }
        for (k, v) in &c.env {
            if k.is_empty() || k.len() > MAX_ENV_KEY_BYTES || v.len() > MAX_ENV_VAL_BYTES {
                return Err(SyncError::Validation {
                    domain: "containers".into(),
                    reason: format!("Container '{}' env '{k}' exceeds size limits", c.id),
                });
            }
        }
        if c.etps.len() > MAX_ETP_BINDINGS {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' declares {} ETPs, exceeding maximum {}",
                    c.id,
                    c.etps.len(),
                    MAX_ETP_BINDINGS
                ),
            });
        }
        let mut seen_etps = HashSet::with_capacity(c.etps.len());
        for etp_id in &mut c.etps {
            trim_in_place(etp_id);
            if etp_id.is_empty() {
                return Err(SyncError::Validation {
                    domain: "containers".into(),
                    reason: format!("Container '{}' contains empty ETP id", c.id),
                });
            }
            if !seen_etps.insert(etp_id.clone()) {
                return Err(SyncError::Validation {
                    domain: "containers".into(),
                    reason: format!("Container '{}' has duplicate ETP id '{etp_id}'", c.id),
                });
            }
        }
        if !c.etps.is_empty() && c.max_etp_calls == 0 {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' binds ETPs and must explicitly set max_etp_calls (1..={MAX_ETP_CALLS})",
                    c.id
                ),
            });
        }
        if c.slice_fuel < MIN_FUEL_LIMIT || c.slice_fuel > MAX_FUEL_LIMIT {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' slice_fuel {} out of bounds",
                    c.id, c.slice_fuel
                ),
            });
        }
        if c.max_concurrency_per_core == 0 || c.max_concurrency_per_core > MAX_CONCURRENCY_PER_CORE
        {
            return Err(SyncError::Validation {
                domain: "containers".into(),
                reason: format!(
                    "Container '{}' max_concurrency_per_core {} out of bounds (1..={MAX_CONCURRENCY_PER_CORE})",
                    c.id, c.max_concurrency_per_core
                ),
            });
        }
    }

    Ok(())
}

pub fn validate_containers_with_etps(
    containers: &[ContainerSyncConfig],
    etps: &[super::etp::EtpSyncConfig],
) -> Result<(), SyncError> {
    let known: HashSet<&str> = etps.iter().map(|e| e.id.as_str()).collect();
    for c in containers {
        for etp_id in &c.etps {
            if !known.contains(etp_id.as_str()) {
                return Err(SyncError::Validation {
                    domain: "containers".into(),
                    reason: format!("Container '{}' references unknown ETP '{}'", c.id, etp_id),
                });
            }
        }
    }
    Ok(())
}

pub fn compile_containers_to_binary(
    containers: &[ContainerSyncConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    compile_vlda_artifact(
        "containers",
        TAG_CONTAINERS,
        CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        containers.len().saturating_mul(256),
        containers,
    )
}

pub fn unpack_containers_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<ContainerSyncConfig>), SyncError> {
    unpack_vlda_artifact(
        "containers",
        TAG_CONTAINERS,
        Some(CURRENT_COMPILER_VERSION),
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_validate_roundtrip() {
        let sha = "a".repeat(64);
        let json = format!(
            r#"{{
                "schema_version": 1,
                "containers": [{{
                    "id": " hello-worker ",
                    "artifact_sha256": "{sha}",
                    "env": {{ "API_MODE": "prod" }},
                    "max_request_body_bytes": 16384
                }}]
            }}"#
        );
        let mut list = parse_containers(json.as_bytes()).unwrap();
        validate_containers(&mut list).unwrap();
        assert_eq!(list[0].id, "hello-worker");
        assert_eq!(list[0].max_request_body_bytes, 16384);

        let bin = compile_containers_to_binary(&list, 7, [0x11u8; 32]).unwrap();
        let (hdr, restored) = unpack_containers_from_binary(&bin).unwrap();
        assert_eq!(hdr.revision, 7);
        assert_eq!(restored, list);
    }
}
