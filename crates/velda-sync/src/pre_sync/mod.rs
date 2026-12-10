pub mod control_plane;
pub mod local_file;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tracing::warn;

use crate::domain::is_valid_domain;
use crate::post_sync;
use crate::{ManifestConfig, ManifestFileEntry, ManifestFiles, SyncError};

pub use control_plane::{ControlPlaneProvider, FetchedSnapshot, decompress_payload};
pub use local_file::LocalFileProvider;

use control_plane::encode_hex_sha256;

#[derive(Debug, Clone)]
pub enum Provider {
    LocalFile(LocalFileProvider),
    ControlPlane(ControlPlaneProvider),
}

pub const STAGED_HASH_FILE: &str = "snapshot.sha256";

pub enum CandidateAcquisition {
    UpToDate,
    Local {
        manifest: ManifestConfig,
        manifest_bytes: Vec<u8>,
    },
    ControlPlane {
        manifest: ManifestConfig,
        manifest_bytes: Vec<u8>,
        snapshot_hash: String,
        domains: HashMap<String, Vec<u8>>,
        from_remote: bool,
    },
}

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

    pub fn staging_dir(&self) -> &std::path::Path {
        &self.staging_dir
    }

    pub async fn acquire_candidate(
        &self,
        current_revision: u64,
        current_hash: Option<&str>,
    ) -> Result<CandidateAcquisition, SyncError> {
        match &self.provider {
            Provider::LocalFile(local) => {
                let (manifest, manifest_bytes) = self.acquire_local_manifest(local).await?;
                Ok(CandidateAcquisition::Local {
                    manifest,
                    manifest_bytes,
                })
            }
            Provider::ControlPlane(cp) => {
                self.acquire_control_plane_candidate(cp, current_revision, current_hash)
                    .await
            }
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
                Ok(fs::read(&file_path)?)
            }
        }
    }

    pub fn commit_staged_snapshot(
        &self,
        manifest_bytes: &[u8],
        snapshot_hash: &str,
        domains: &HashMap<String, Vec<u8>>,
    ) -> Result<(), SyncError> {
        fs::create_dir_all(&self.staging_dir)?;
        for (domain, bytes) in domains {
            if !is_valid_domain(domain) {
                return Err(SyncError::Manifest(format!(
                    "Refusing to stage unsupported domain '{domain}'"
                )));
            }
            post_sync::write_atomic(&self.staging_dir.join(format!("{domain}.json")), bytes)?;
        }
        post_sync::write_atomic(&self.staging_dir.join("manifest.json"), manifest_bytes)?;
        post_sync::write_atomic(
            &self.staging_dir.join(STAGED_HASH_FILE),
            snapshot_hash.as_bytes(),
        )?;
        Ok(())
    }

    pub async fn fetch_artifact_bytes(&self, sha256: &str) -> Result<Vec<u8>, SyncError> {
        match &self.provider {
            Provider::ControlPlane(cp) => cp.fetch_artifact(sha256).await,
            Provider::LocalFile(local) => {
                let zst_rel = format!("artifacts/{sha256}.wasm.zst");
                if let Ok(zst_bytes) = local.read_file(&zst_rel).await {
                    return decompress_payload(&zst_bytes).map_err(|e| {
                        SyncError::Manifest(format!(
                            "Failed decompressing local artifact '{zst_rel}': {e}"
                        ))
                    });
                }
                let raw_rel = format!("artifacts/{sha256}.wasm");
                local.read_file(&raw_rel).await.map_err(|e| {
                    SyncError::Manifest(format!(
                        "Missing local custom_container artifact '{raw_rel}' (or '{zst_rel}'): {e}"
                    ))
                })
            }
        }
    }

    async fn acquire_local_manifest(
        &self,
        local: &LocalFileProvider,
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

    async fn acquire_control_plane_candidate(
        &self,
        cp: &ControlPlaneProvider,
        current_revision: u64,
        current_hash: Option<&str>,
    ) -> Result<CandidateAcquisition, SyncError> {
        let staged_manifest_path = self.staging_dir.join("manifest.json");
        let staged_hash_path = self.staging_dir.join(STAGED_HASH_FILE);

        let effective_hash = current_hash.map(str::to_string).or_else(|| {
            fs::read_to_string(&staged_hash_path)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });
        let effective_rev = if current_revision > 0 {
            current_revision
        } else {
            fs::read(&staged_manifest_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<ManifestConfig>(&b).ok())
                .map_or(0, |m| m.revision)
        };

        if !cp.endpoint().is_empty() {
            match cp
                .fetch_snapshot(effective_rev, effective_hash.as_deref())
                .await
            {
                Ok(None) => return Ok(CandidateAcquisition::UpToDate),
                Ok(Some(snapshot)) => {
                    let mut domain_names: Vec<&String> = snapshot.domains.keys().collect();
                    domain_names.sort();

                    let mut files = Vec::with_capacity(domain_names.len());
                    for name in domain_names {
                        let raw = &snapshot.domains[name];
                        let digest: [u8; 32] = Sha256::digest(raw).into();
                        files.push(ManifestFileEntry {
                            name: name.clone(),
                            path: format!("{name}.json"),
                            required: matches!(
                                name.as_str(),
                                "listeners" | "routes" | "upstreams" | "plugins"
                            ),
                            revision: Some(snapshot.revision),
                            hash: Some(encode_hex_sha256(&digest)),
                        });
                    }

                    let manifest = ManifestConfig {
                        schema_version: 1,
                        revision: snapshot.revision,
                        configuration: ManifestFiles { files },
                    };
                    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| {
                        SyncError::InvalidJson {
                            domain: "manifest".into(),
                            reason: e.to_string(),
                        }
                    })?;

                    return Ok(CandidateAcquisition::ControlPlane {
                        manifest,
                        manifest_bytes,
                        snapshot_hash: snapshot.sha256_hex,
                        domains: snapshot.domains,
                        from_remote: true,
                    });
                }
                Err(e) => {
                    if current_hash.is_some() || !staged_manifest_path.is_file() {
                        return Err(e);
                    }
                    warn!(
                        endpoint = %cp.endpoint(),
                        error = %e,
                        "Control Plane request failed; falling back to staged LKG"
                    );
                }
            }
        }

        if staged_manifest_path.is_file() {
            let manifest_bytes = fs::read(&staged_manifest_path)?;
            let manifest: ManifestConfig =
                serde_json::from_slice(&manifest_bytes).map_err(|e| SyncError::InvalidJson {
                    domain: "manifest".into(),
                    reason: e.to_string(),
                })?;

            if manifest.schema_version != 1 {
                return Err(SyncError::Manifest(format!(
                    "Unsupported manifest schema_version {}; expected 1",
                    manifest.schema_version
                )));
            }

            let mut domains = HashMap::with_capacity(manifest.configuration.files.len());
            for entry in &manifest.configuration.files {
                if !is_valid_domain(&entry.name) {
                    return Err(SyncError::Manifest(format!(
                        "Unsupported staged domain '{}'",
                        entry.name
                    )));
                }
                let p = self.staging_dir.join(&entry.path);
                if p.is_file() {
                    domains.insert(entry.name.clone(), fs::read(&p)?);
                } else if entry.required {
                    return Err(SyncError::Manifest(format!(
                        "Required staged file '{}' missing at '{}'",
                        entry.name,
                        p.display()
                    )));
                }
            }

            let snapshot_hash = effective_hash.unwrap_or_else(|| {
                let d: [u8; 32] = Sha256::digest(&manifest_bytes).into();
                encode_hex_sha256(&d)
            });

            return Ok(CandidateAcquisition::ControlPlane {
                manifest,
                manifest_bytes,
                snapshot_hash,
                domains,
                from_remote: false,
            });
        }

        Err(SyncError::Manifest(format!(
            "Control Plane candidate manifest not found at {} (endpoint: {})",
            staged_manifest_path.display(),
            cp.endpoint()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        let CandidateAcquisition::Local {
            manifest,
            manifest_bytes,
        } = stage.acquire_candidate(0, None).await.unwrap()
        else {
            panic!("expected local acquisition");
        };
        assert_eq!(manifest.revision, 12);
        assert!(!manifest_bytes.is_empty());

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

        let CandidateAcquisition::ControlPlane {
            manifest,
            domains,
            from_remote,
            ..
        } = stage.acquire_candidate(0, None).await.unwrap()
        else {
            panic!("expected control plane fallback");
        };
        assert!(!from_remote);
        assert_eq!(manifest.revision, 88);
        assert_eq!(domains.get("routes").unwrap(), b"[]");
    }
}
