use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::SyncError;

pub mod etp;
pub mod listener;
pub mod plugin;
pub mod policy;
pub mod route;
pub mod tls;
pub mod upstream;

pub use policy::validate_streaming_policy;

pub(crate) const MAGIC_BYTES: [u8; 4] = *b"VLDA";
pub(crate) const CURRENT_FORMAT_VERSION: u32 = 1;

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

pub(crate) const DOMAIN_HEADER_SIZE: usize = std::mem::size_of::<DomainHeader>();

#[inline]
pub(crate) fn trim_in_place(s: &mut String) {
    let trimmed = s.trim();
    if trimmed.len() != s.len() {
        *s = trimmed.to_string();
    }
}

pub(crate) fn write_atomic(target: &Path, content: &[u8]) -> Result<(), SyncError> {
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
    Ok(())
}

pub(crate) fn persist_domain_artifacts(
    storage_dir: &Path,
    domain: &str,
    json_bytes: &[u8],
    bin_bytes: &[u8],
) -> Result<(), SyncError> {
    write_atomic(
        &storage_dir.join("config").join(format!("{domain}.json")),
        json_bytes,
    )?;
    write_atomic(
        &storage_dir.join("runtime").join(format!("{domain}.bin")),
        bin_bytes,
    )
}

pub(crate) fn compile_vlda_artifact<T: Serialize + ?Sized>(
    domain: &str,
    domain_tag: [u8; 8],
    compiler_version: u32,
    revision: u64,
    source_checksum: [u8; 32],
    estimated_payload_cap: usize,
    payload: &T,
) -> Result<Vec<u8>, SyncError> {
    let mut binary_output = Vec::with_capacity(DOMAIN_HEADER_SIZE + estimated_payload_cap);
    binary_output.resize(DOMAIN_HEADER_SIZE, 0);

    bincode::serialize_into(&mut binary_output, payload).map_err(|e| SyncError::Compile {
        domain: domain.into(),
        reason: e.to_string(),
    })?;

    let payload_len = binary_output.len() - DOMAIN_HEADER_SIZE;
    let mut hasher = Sha256::new();
    hasher.update(&binary_output[DOMAIN_HEADER_SIZE..]);
    let payload_checksum: [u8; 32] = hasher.finalize().into();

    let header = DomainHeader {
        magic: MAGIC_BYTES,
        format_version: CURRENT_FORMAT_VERSION,
        compiler_version,
        schema_version: 1,
        domain_tag,
        revision,
        source_checksum,
        payload_size: payload_len as u64,
        payload_checksum,
    };

    let header_bytes = bincode::serialize(&header).map_err(|e| SyncError::Compile {
        domain: domain.into(),
        reason: e.to_string(),
    })?;
    binary_output[..DOMAIN_HEADER_SIZE].copy_from_slice(&header_bytes);

    Ok(binary_output)
}

pub(crate) fn unpack_vlda_artifact<T: DeserializeOwned>(
    domain: &str,
    expected_tag: [u8; 8],
    expected_compiler_version: Option<u32>,
    bytes: &[u8],
) -> Result<(DomainHeader, T), SyncError> {
    if bytes.len() < DOMAIN_HEADER_SIZE {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: "Artifact smaller than header size".into(),
        });
    }

    let header: DomainHeader =
        bincode::deserialize(&bytes[..DOMAIN_HEADER_SIZE]).map_err(|e| SyncError::Compile {
            domain: domain.into(),
            reason: format!("Corrupted header: {e}"),
        })?;

    if header.magic != MAGIC_BYTES {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: "Invalid magic bytes".into(),
        });
    }

    if header.domain_tag != expected_tag {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: "Domain tag mismatch".into(),
        });
    }

    if let Some(expected_ver) = expected_compiler_version
        && header.compiler_version != expected_ver
    {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: format!(
                "Compiler version mismatch: artifact has {}, runtime expects {expected_ver}",
                header.compiler_version
            ),
        });
    }

    let payload_bytes = &bytes[DOMAIN_HEADER_SIZE..];
    if payload_bytes.len() as u64 != header.payload_size {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: "Payload size mismatch".into(),
        });
    }

    let mut hasher = Sha256::new();
    hasher.update(payload_bytes);
    let actual_hash: [u8; 32] = hasher.finalize().into();
    if actual_hash != header.payload_checksum {
        return Err(SyncError::Compile {
            domain: domain.into(),
            reason: "Payload checksum mismatch".into(),
        });
    }

    let payload: T = bincode::deserialize(payload_bytes).map_err(|e| SyncError::Compile {
        domain: domain.into(),
        reason: format!("Failed to deserialize: {e}"),
    })?;

    Ok((header, payload))
}
