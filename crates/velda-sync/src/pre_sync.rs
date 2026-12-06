use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tracing::warn;

use crate::provider::Provider;
use crate::provider::control_plane::decompress_payload;
use crate::{ManifestConfig, ManifestFileEntry, ManifestFiles, SyncError};

#[derive(Debug, Clone)]
pub struct PreSyncStage {
    provider: Provider,
    staging_dir: PathBuf,
}

impl PreSyncStage {
    pub fn new(provider: Provider, staging_dir: impl Into<PathBuf>) -> Self {
        Self {
            provider,
            staging_dir: staging_dir.into(),
        }
    }

    pub async fn acquire_manifest(&self) -> Result<(ManifestConfig, Vec<u8>), SyncError> {
        match &self.provider {
            Provider::LocalFile(local) => self.acquire_local_manifest(local).await,
            Provider::ControlPlane(cp) => self.acquire_control_plane_manifest(cp).await,
        }
    }

    pub async fn read_domain_file(&self, relative_path: &str) -> Result<Vec<u8>, SyncError> {
        match &self.provider {
            Provider::LocalFile(local) => local.read_file(relative_path).await,
            Provider::ControlPlane(_) => {
                let file_path = self.staging_dir.join(relative_path);
                if !file_path.exists() {
                    return Err(SyncError::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!(
                            "Staged configuration file not found: {}",
                            file_path.display()
                        ),
                    )));
                }
                let bytes = fs::read(&file_path)?;
                Ok(bytes)
            }
        }
    }

    async fn acquire_local_manifest(
        &self,
        local: &crate::provider::LocalFileProvider,
    ) -> Result<(ManifestConfig, Vec<u8>), SyncError> {
        let bytes = local.read_file("manifest.json").await.map_err(|e| {
            SyncError::Manifest(format!(
                "Required manifest.json missing in configuration directory: {e}"
            ))
        })?;

        let manifest: ManifestConfig =
            serde_json::from_slice(&bytes).map_err(|e| SyncError::InvalidJson {
                domain: "manifest".into(),
                reason: e.to_string(),
            })?;

        if manifest.schema_version != 1 {
            return Err(SyncError::Manifest(format!(
                "Unsupported manifest schema_version {}; expected 1",
                manifest.schema_version
            )));
        }

        Ok((manifest, bytes))
    }

    async fn acquire_control_plane_manifest(
        &self,
        cp: &crate::provider::ControlPlaneProvider,
    ) -> Result<(ManifestConfig, Vec<u8>), SyncError> {
        fs::create_dir_all(&self.staging_dir)?;
        let manifest_path = self.staging_dir.join("manifest.json");

        let (current_manifest_rev, domain_revisions) = fs::read(&manifest_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ManifestConfig>(&bytes).ok())
            .map(|m| {
                let revs = m
                    .configuration
                    .files
                    .iter()
                    .filter_map(|f| f.revision.map(|r| (f.name.clone(), r)))
                    .collect();
                (m.revision, revs)
            })
            .unwrap_or_else(|| (0, HashMap::new()));

        if !cp.endpoint().is_empty() {
            match cp.fetch_delta(current_manifest_rev, domain_revisions).await {
                Ok(Some(response)) => {
                    let mut existing_manifest = fs::read(&manifest_path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<ManifestConfig>(&bytes).ok())
                        .unwrap_or(ManifestConfig {
                            schema_version: 1,
                            revision: response.manifest_revision,
                            configuration: ManifestFiles { files: Vec::new() },
                        });

                    existing_manifest.revision = response.manifest_revision;

                    for delta in response.updated_domains {
                        let decompressed =
                            decompress_payload(&delta.compressed_json).map_err(|e| {
                                SyncError::Validation {
                                    domain: delta.domain.clone(),
                                    reason: format!("Decompression failed: {e}"),
                                }
                            })?;

                        if delta.sha256.len() == 32 {
                            let mut hasher = Sha256::new();
                            hasher.update(&decompressed);
                            let actual_hash: [u8; 32] = hasher.finalize().into();
                            if actual_hash != delta.sha256.as_slice() {
                                return Err(SyncError::Validation {
                                    domain: delta.domain.clone(),
                                    reason: "SHA-256 payload checksum mismatch from Control Plane"
                                        .into(),
                                });
                            }
                        }

                        let domain_filename = format!("{}.json", delta.domain);
                        fs::write(self.staging_dir.join(&domain_filename), &decompressed)?;

                        if let Some(entry) = existing_manifest
                            .configuration
                            .files
                            .iter_mut()
                            .find(|f| f.name == delta.domain)
                        {
                            entry.revision = Some(delta.revision);
                            entry.path = domain_filename;
                        } else {
                            existing_manifest
                                .configuration
                                .files
                                .push(ManifestFileEntry {
                                    name: delta.domain.clone(),
                                    path: domain_filename,
                                    required: true,
                                    revision: Some(delta.revision),
                                    hash: None,
                                });
                        }
                    }

                    let new_manifest_bytes = serde_json::to_vec_pretty(&existing_manifest)
                        .map_err(|e| SyncError::InvalidJson {
                            domain: "manifest".into(),
                            reason: e.to_string(),
                        })?;
                    fs::write(&manifest_path, &new_manifest_bytes)?;

                    return Ok((existing_manifest, new_manifest_bytes));
                }
                Ok(None) => {}
                Err(e) => {
                    if !manifest_path.is_file() {
                        return Err(e);
                    }
                    warn!(
                        endpoint = %cp.endpoint(),
                        error = %e,
                        "Control Plane RPC failed; falling back to staged LKG"
                    );
                }
            }
        }

        if manifest_path.is_file() {
            let bytes = fs::read(&manifest_path)?;
            let manifest: ManifestConfig =
                serde_json::from_slice(&bytes).map_err(|e| SyncError::InvalidJson {
                    domain: "manifest".into(),
                    reason: e.to_string(),
                })?;

            if manifest.schema_version != 1 {
                return Err(SyncError::Manifest(format!(
                    "Unsupported manifest schema_version {}; expected 1",
                    manifest.schema_version
                )));
            }

            return Ok((manifest, bytes));
        }

        Err(SyncError::Manifest(format!(
            "Control Plane candidate manifest not found at {} (endpoint: {})",
            manifest_path.display(),
            cp.endpoint()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{ControlPlaneProvider, LocalFileProvider};
    use tempfile::tempdir;

    #[tokio::test]
    async fn local_manifest() {
        let tmp = tempdir().unwrap();
        let manifest_content = r#"{
            "schema_version": 1,
            "revision": 12,
            "configuration": {
                "files": [
                    { "name": "routes", "path": "routes.json", "required": true }
                ]
            }
        }"#;
        fs::write(tmp.path().join("manifest.json"), manifest_content).unwrap();
        fs::write(tmp.path().join("routes.json"), "[]").unwrap();

        let stage = PreSyncStage::new(
            Provider::LocalFile(LocalFileProvider::new(tmp.path())),
            tmp.path().join("staging"),
        );

        let (manifest, bytes) = stage.acquire_manifest().await.unwrap();
        assert_eq!(manifest.revision, 12);
        assert!(!bytes.is_empty());

        let routes = stage.read_domain_file("routes.json").await.unwrap();
        assert_eq!(routes, b"[]");
    }

    #[tokio::test]
    async fn control_plane_fallback() {
        let tmp = tempdir().unwrap();
        let staging = tmp.path().join("staging");
        fs::create_dir_all(&staging).unwrap();

        let manifest_content = r#"{
            "schema_version": 1,
            "revision": 88,
            "configuration": {
                "files": [
                    { "name": "routes", "path": "routes.json", "required": true }
                ]
            }
        }"#;
        fs::write(staging.join("manifest.json"), manifest_content).unwrap();
        fs::write(staging.join("routes.json"), "[]").unwrap();

        let cp = ControlPlaneProvider::new("");
        let stage = PreSyncStage::new(Provider::ControlPlane(cp), &staging);

        let (manifest, bytes) = stage.acquire_manifest().await.unwrap();
        assert_eq!(manifest.revision, 88);
        assert!(!bytes.is_empty());

        let routes = stage.read_domain_file("routes.json").await.unwrap();
        assert_eq!(routes, b"[]");
    }
}
