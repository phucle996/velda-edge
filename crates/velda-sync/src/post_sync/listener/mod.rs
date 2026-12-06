mod host_port;
mod schema;
mod validate;

#[cfg(test)]
mod tests;

use std::path::Path;

use super::{compile_vlda_artifact, persist_domain_artifacts, unpack_vlda_artifact};
use crate::SyncError;

pub use schema::*;
pub use validate::{validate_listeners, validate_listeners_with_lkg};

pub fn parse_listeners(payload: &[u8]) -> Result<Vec<ListenerConfig>, SyncError> {
    let file: ListenersFile =
        serde_json::from_slice(payload).map_err(|e| SyncError::InvalidJson {
            domain: "listeners".into(),
            reason: e.to_string(),
        })?;

    if file.schema_version != 1 {
        return Err(SyncError::Validation {
            domain: "listeners".into(),
            reason: format!(
                "Unsupported schema_version {}; expected 1",
                file.schema_version
            ),
        });
    }

    Ok(file.listeners)
}

pub fn compile_listeners_to_binary(
    listeners: &[ListenerConfig],
    revision: u64,
    source_checksum: [u8; 32],
) -> Result<Vec<u8>, SyncError> {
    compile_vlda_artifact(
        "listeners",
        schema::TAG_LISTENERS,
        schema::CURRENT_COMPILER_VERSION,
        revision,
        source_checksum,
        listeners.len().saturating_mul(128),
        listeners,
    )
}

pub fn unpack_listeners_from_binary(
    bytes: &[u8],
) -> Result<(DomainHeader, Vec<ListenerConfig>), SyncError> {
    unpack_vlda_artifact(
        "listeners",
        schema::TAG_LISTENERS,
        Some(schema::CURRENT_COMPILER_VERSION),
        bytes,
    )
}

pub fn persist_listeners(
    storage_dir: &Path,
    json_bytes: &[u8],
    bin_bytes: &[u8],
) -> Result<(), SyncError> {
    persist_domain_artifacts(storage_dir, "listeners", json_bytes, bin_bytes)
}
