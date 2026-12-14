pub mod cross_validate;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::SyncError;
use crate::domain::{self, is_valid_domain};
use crate::post_sync::{self, IpcNotifier};
use crate::pre_sync::{CandidateAcquisition, PreSyncStage, Provider, STAGED_HASH_FILE};

pub use cross_validate::{validate_streaming_policy, validate_target_upstream_references};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    Updated { changed_domains: Vec<String> },
    Unchanged,
}

struct PendingArtifact {
    name: String,
    revision: u64,
    checksum: [u8; 32],
    raw_json: Vec<u8>,
    bin_bytes: Vec<u8>,
}

pub struct SyncComposition {
    pub stage: PreSyncStage,
    pub storage_dir: PathBuf,
    pub notifier: IpcNotifier,
    domain_state: HashMap<String, (u64, [u8; 32])>,
    manifest_revision: Option<u64>,
    manifest_checksum: Option<[u8; 32]>,
    active_snapshot_hash: Option<String>,
}

impl SyncComposition {
    pub fn new(
        provider: Provider,
        storage_dir: impl Into<PathBuf>,
        socket_path: impl Into<PathBuf>,
    ) -> Self {
        let storage = storage_dir.into();
        let staging_dir = storage.join("staging");
        let stage = PreSyncStage::new(provider, staging_dir);
        Self::with_stage(stage, storage, socket_path)
    }

    pub fn with_stage(
        stage: PreSyncStage,
        storage_dir: impl Into<PathBuf>,
        socket_path: impl Into<PathBuf>,
    ) -> Self {
        let storage = storage_dir.into();
        let mut comp = Self {
            stage,
            storage_dir: storage,
            notifier: IpcNotifier::new(socket_path),
            domain_state: HashMap::new(),
            manifest_revision: None,
            manifest_checksum: None,
            active_snapshot_hash: None,
        };
        comp.hydrate_from_lkg();
        comp
    }

    pub fn active_snapshot_hash(&self) -> Option<&str> {
        self.active_snapshot_hash.as_deref()
    }

    fn hydrate_from_lkg(&mut self) {
        let manifest_path = self.storage_dir.join("config/manifest.json");
        if let Ok(bytes) = fs::read(&manifest_path)
            && let Ok(manifest) = serde_json::from_slice::<crate::ManifestConfig>(&bytes)
        {
            self.manifest_revision = Some(manifest.revision);
            self.manifest_checksum = Some(Sha256::digest(&bytes).into());
        }

        let hash_path = self.stage.staging_dir().join(STAGED_HASH_FILE);
        if let Ok(h) = fs::read_to_string(&hash_path) {
            let trimmed = h.trim();
            if !trimmed.is_empty() {
                self.active_snapshot_hash = Some(trimmed.to_string());
            }
        }

        let runtime_dir = self.storage_dir.join("runtime");
        for name in [
            "listeners",
            "routes",
            "upstreams",
            "containers",
            "ai",
            "plugins",
            "tls",
        ] {
            let bin_path = runtime_dir.join(format!("{name}.bin"));
            if let Ok(bytes) = fs::read(&bin_path)
                && bytes.len() >= domain::DOMAIN_HEADER_SIZE
                && let Ok(header) = bincode::deserialize::<domain::DomainHeader>(
                    &bytes[..domain::DOMAIN_HEADER_SIZE],
                )
                && header.magic == domain::MAGIC_BYTES
            {
                let expected_version = match name {
                    "listeners" => domain::listener::CURRENT_COMPILER_VERSION,
                    "routes" => domain::route::CURRENT_COMPILER_VERSION,
                    "upstreams" => domain::upstream::CURRENT_COMPILER_VERSION,
                    "containers" => domain::container::CURRENT_COMPILER_VERSION,
                    "ai" => domain::ai::CURRENT_COMPILER_VERSION,
                    "plugins" => domain::plugin::CURRENT_COMPILER_VERSION,
                    "tls" => domain::tls::CURRENT_COMPILER_VERSION,
                    _ => header.compiler_version,
                };
                if header.compiler_version != expected_version {
                    self.active_snapshot_hash = None;
                    self.manifest_revision = None;
                    self.manifest_checksum = None;
                    let _ = fs::remove_file(self.stage.staging_dir().join(STAGED_HASH_FILE));
                    continue;
                }
                self.domain_state
                    .insert(name.to_string(), (header.revision, header.source_checksum));
            }
        }

        let etp_bin = runtime_dir.join("etp.bin");
        let etp_json = self.storage_dir.join("config/etp.json");
        if let (Ok(bin_bytes), Ok(json_bytes)) = (fs::read(&etp_bin), fs::read(&etp_json))
            && let Ok(etp_file) = domain::etp::unpack_etps(&bin_bytes)
        {
            let checksum: [u8; 32] = Sha256::digest(&json_bytes).into();
            self.domain_state
                .insert("etp".to_string(), (etp_file.revision, checksum));
        }
    }

    pub async fn reconcile(&mut self) -> Result<SyncOutcome, SyncError> {
        let acquired = self
            .stage
            .acquire_candidate(
                self.manifest_revision.unwrap_or(0),
                self.active_snapshot_hash.as_deref(),
            )
            .await?;

        let (manifest, manifest_bytes, cp_payload) = match acquired {
            CandidateAcquisition::UpToDate => return Ok(SyncOutcome::Unchanged),
            CandidateAcquisition::Local {
                manifest,
                manifest_bytes,
            } => (manifest, manifest_bytes, None),
            CandidateAcquisition::ControlPlane {
                manifest,
                manifest_bytes,
                snapshot_hash,
                domains,
                from_remote,
            } => (
                manifest,
                manifest_bytes,
                Some((snapshot_hash, domains, from_remote)),
            ),
        };

        let manifest_checksum: [u8; 32] = Sha256::digest(&manifest_bytes).into();
        if cp_payload.is_none()
            && let (Some(curr_rev), Some(curr_hash)) =
                (self.manifest_revision, self.manifest_checksum)
            && manifest.revision == curr_rev
            && manifest_checksum == curr_hash
        {
            return Ok(SyncOutcome::Unchanged);
        }

        let mut seen_domains = HashSet::with_capacity(manifest.configuration.files.len());
        let mut unique_files = Vec::with_capacity(manifest.configuration.files.len());
        for entry in &manifest.configuration.files {
            if seen_domains.insert(entry.name.as_str()) {
                unique_files.push(entry);
            }
        }
        unique_files.sort_by_key(|f| domain_load_rank(&f.name));

        let mut changed_raw: HashMap<String, (u64, [u8; 32], Vec<u8>)> =
            HashMap::with_capacity(unique_files.len());
        let mut ordered_changed: Vec<String> = Vec::with_capacity(unique_files.len());

        for file_entry in unique_files {
            if !is_valid_domain(&file_entry.name) {
                return Err(SyncError::Manifest(format!(
                    "Unsupported domain '{}'",
                    file_entry.name
                )));
            }

            let content = match &cp_payload {
                Some((_, domains, _)) => match domains.get(&file_entry.name) {
                    Some(bytes) => bytes.clone(),
                    None => {
                        if file_entry.required {
                            return Err(SyncError::Manifest(format!(
                                "Required configuration domain '{}' missing from Control Plane snapshot",
                                file_entry.name
                            )));
                        }
                        continue;
                    }
                },
                None => match self.stage.read_domain_file(&file_entry.path).await {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        if file_entry.required {
                            return Err(SyncError::Manifest(format!(
                                "Required configuration file '{}' missing at '{}': {err}",
                                file_entry.name, file_entry.path
                            )));
                        }
                        continue;
                    }
                },
            };

            let checksum: [u8; 32] = Sha256::digest(&content).into();
            let domain_rev = file_entry.revision.unwrap_or(manifest.revision);

            let is_newer = match self.domain_state.get(&file_entry.name) {
                Some(&(curr_rev, curr_hash)) => {
                    curr_hash != checksum && (cp_payload.is_some() || domain_rev > curr_rev)
                }
                None => true,
            };

            if is_newer {
                ordered_changed.push(file_entry.name.clone());
                changed_raw.insert(file_entry.name.clone(), (domain_rev, checksum, content));
            }
        }

        if ordered_changed.is_empty() {
            self.manifest_revision = Some(manifest.revision);
            self.manifest_checksum = Some(manifest_checksum);
            if let Some((snapshot_hash, domains, from_remote)) = cp_payload {
                if from_remote {
                    self.stage
                        .commit_staged_snapshot(&manifest_bytes, &snapshot_hash, &domains)?;
                }
                self.active_snapshot_hash = Some(snapshot_hash);
            }
            return Ok(SyncOutcome::Unchanged);
        }

        let current_lkg_listeners = post_sync::load_lkg_listeners(&self.storage_dir);
        let eff_listeners = if let Some((_, _, bytes)) = changed_raw.get("listeners") {
            let mut parsed = domain::listener::parse_listeners(bytes)?;
            domain::listener::validate_listeners_with_lkg(&mut parsed, &current_lkg_listeners)?;
            parsed
        } else {
            current_lkg_listeners
        };

        let eff_upstreams = if let Some((_, _, bytes)) = changed_raw.get("upstreams") {
            let mut parsed = domain::upstream::parse_upstreams(bytes)?;
            domain::upstream::validate_upstreams(&mut parsed)?;
            parsed
        } else {
            post_sync::load_lkg_upstreams(&self.storage_dir)
        };

        let eff_containers = if let Some((_, _, bytes)) = changed_raw.get("containers") {
            let mut parsed = domain::container::parse_containers(bytes)?;
            domain::container::validate_containers(&mut parsed)?;
            parsed
        } else {
            post_sync::load_lkg_containers(&self.storage_dir)
        };

        let eff_ai = if let Some((_, _, bytes)) = changed_raw.get("ai") {
            let mut parsed = domain::ai::parse_ai(bytes)?;
            domain::ai::validate_ai(&mut parsed)?;
            parsed
        } else {
            post_sync::load_lkg_ai(&self.storage_dir)
        };

        let eff_tls = if let Some((_, _, bytes)) = changed_raw.get("tls") {
            let mut parsed = domain::tls::parse_tls(bytes)?;
            domain::tls::validate_tls(&mut parsed)?;
            Some(parsed)
        } else {
            None
        };

        let (eff_etp_file, eff_etps) = if let Some((_, _, bytes)) = changed_raw.get("etp") {
            let parsed = domain::etp::parse_etps(bytes)?;
            domain::etp::validate_etps(&parsed)?;
            let list = parsed.etps.clone();
            (Some(parsed), list)
        } else {
            (None, post_sync::load_lkg_etps(&self.storage_dir))
        };

        if changed_raw.contains_key("containers") || changed_raw.contains_key("etp") {
            domain::container::validate_containers_with_etps(&eff_containers, &eff_etps)?;
        }
        if changed_raw.contains_key("ai")
            || changed_raw.contains_key("listeners")
            || changed_raw.contains_key("etp")
        {
            domain::ai::validate_ai_listeners(&eff_listeners, &eff_etps, &eff_ai)?;
        }

        let eff_plugins = if let Some((_, _, bytes)) = changed_raw.get("plugins") {
            let mut parsed = domain::plugin::parse_plugins(bytes)?;
            domain::plugin::validate_plugins_with_etps(&mut parsed, &eff_etps)?;
            parsed
        } else {
            post_sync::load_lkg_plugins(&self.storage_dir)
        };

        let eff_routes = if let Some((_, _, bytes)) = changed_raw.get("routes") {
            let mut parsed = domain::route::parse_routes(bytes)?;
            domain::route::validate_routes(&mut parsed)?;
            parsed
        } else {
            post_sync::load_lkg_routes(&self.storage_dir)
        };

        if changed_raw.contains_key("etp") {
            domain::etp::validate_plugin_etp_references(&eff_plugins, &eff_etps)?;
        }
        if changed_raw.contains_key("upstreams") || changed_raw.contains_key("plugins") {
            validate_target_upstream_references(&eff_plugins, &eff_upstreams)?;
        }
        if !eff_routes.is_empty()
            && (changed_raw.contains_key("routes")
                || changed_raw.contains_key("plugins")
                || changed_raw.contains_key("listeners")
                || changed_raw.contains_key("containers")
                || changed_raw.contains_key("etp"))
        {
            if !eff_listeners.is_empty() {
                domain::route::validate_routes_with_listeners(&eff_routes, &eff_listeners)?;
            }
            domain::route::validate_routes_with_containers(&eff_routes, &eff_containers)?;
            domain::route::validate_routes_with_etps(&eff_routes, &eff_etps)?;
            domain::route::validate_routes_with_plugins(&eff_routes, &eff_plugins, &eff_listeners)?;
        }
        if !eff_listeners.is_empty() && !eff_routes.is_empty() && !eff_upstreams.is_empty() {
            validate_streaming_policy(&eff_listeners, &eff_routes, &eff_upstreams)?;
        }

        self.reconcile_wasm_artifacts(&eff_plugins, &eff_containers)
            .await?;

        let mut pending = Vec::with_capacity(ordered_changed.len());
        for name in &ordered_changed {
            let (domain_rev, checksum, raw_json) = changed_raw.remove(name).unwrap();
            let bin_bytes = match name.as_str() {
                "listeners" => domain::listener::compile_listeners_to_binary(
                    &eff_listeners,
                    domain_rev,
                    checksum,
                )?,
                "upstreams" => domain::upstream::compile_upstreams_to_binary(
                    &eff_upstreams,
                    domain_rev,
                    checksum,
                )?,
                "containers" => domain::container::compile_containers_to_binary(
                    &eff_containers,
                    domain_rev,
                    checksum,
                )?,
                "ai" => domain::ai::compile_ai_to_binary(&eff_ai, domain_rev, checksum)?,
                "tls" => domain::tls::compile_tls_to_binary(
                    eff_tls.as_ref().unwrap(),
                    domain_rev,
                    checksum,
                )?,
                "etp" => domain::etp::compile_etps(eff_etp_file.as_ref().unwrap())?,
                "routes" => {
                    domain::route::compile_routes_to_binary(&eff_routes, domain_rev, checksum)?
                }
                "plugins" => {
                    domain::plugin::compile_plugins_to_binary(&eff_plugins, domain_rev, checksum)?
                }
                other => {
                    return Err(SyncError::Manifest(format!("Unsupported domain '{other}'")));
                }
            };
            pending.push(PendingArtifact {
                name: name.clone(),
                revision: domain_rev,
                checksum,
                raw_json,
                bin_bytes,
            });
        }

        for art in &pending {
            post_sync::persist_domain_artifacts(
                &self.storage_dir,
                &art.name,
                &art.raw_json,
                &art.bin_bytes,
            )?;
        }

        let manifest_lkg = self.storage_dir.join("config").join("manifest.json");
        post_sync::write_atomic(&manifest_lkg, &manifest_bytes)?;

        let new_snapshot_hash = if let Some((snapshot_hash, domains, from_remote)) = cp_payload {
            if from_remote {
                self.stage
                    .commit_staged_snapshot(&manifest_bytes, &snapshot_hash, &domains)?;
            }
            Some(snapshot_hash)
        } else {
            None
        };

        post_sync::notify_cycle_completed(
            &self.notifier,
            Some(manifest.revision),
            ordered_changed.clone(),
        )
        .await?;

        for art in pending {
            self.domain_state
                .insert(art.name, (art.revision, art.checksum));
        }
        self.manifest_revision = Some(manifest.revision);
        self.manifest_checksum = Some(manifest_checksum);
        if let Some(h) = new_snapshot_hash {
            self.active_snapshot_hash = Some(h);
        }

        Ok(SyncOutcome::Updated {
            changed_domains: ordered_changed,
        })
    }

    async fn reconcile_wasm_artifacts(
        &self,
        plugins: &[domain::plugin::PluginConfig],
        containers: &[domain::container::ContainerSyncConfig],
    ) -> Result<(), SyncError> {
        struct RequiredArtifact {
            sha256: String,
            limits: velda_container::ContainerLimits,
            serverless_body_bytes: Option<u32>,
            domain: &'static str,
        }

        let mut required: Vec<RequiredArtifact> = Vec::new();
        for p in plugins {
            if p.kind == "custom_script" {
                let cfg = velda_plugin::custom::validate_custom_script_config(&p.id, &p.config)
                    .map_err(|e| SyncError::Validation {
                        domain: "plugins".into(),
                        reason: e.to_string(),
                    })?;
                let limits = cfg.container_limits();
                required.push(RequiredArtifact {
                    sha256: cfg.artifact_sha256,
                    limits,
                    serverless_body_bytes: None,
                    domain: "plugins",
                });
            }
        }
        for c in containers {
            required.push(RequiredArtifact {
                sha256: c.artifact_sha256.clone(),
                limits: c.container_limits(),
                serverless_body_bytes: Some(0),
                domain: "containers",
            });
        }
        if required.is_empty() {
            return Ok(());
        }

        let artifacts_dir = self.storage_dir.join("artifacts");
        fs::create_dir_all(&artifacts_dir)?;

        for item in required {
            let wasm_path = artifacts_dir.join(format!("{}.wasm", item.sha256));
            let raw_wasm = if wasm_path.exists() {
                fs::read(&wasm_path)?
            } else {
                let fetched = self.stage.fetch_artifact_bytes(&item.sha256).await?;
                let actual_hash: [u8; 32] = Sha256::digest(&fetched).into();
                let actual_hex = crate::pre_sync::control_plane::encode_hex_sha256(&actual_hash);
                if actual_hex != item.sha256 {
                    return Err(SyncError::Validation {
                        domain: item.domain.into(),
                        reason: format!(
                            "Artifact SHA-256 mismatch: expected {}, got {actual_hex}",
                            item.sha256
                        ),
                    });
                }
                fetched
            };

            match item.serverless_body_bytes {
                Some(body_bytes) => {
                    velda_container::decode_and_validate_serverless(
                        &raw_wasm,
                        item.limits,
                        body_bytes,
                    )
                    .map_err(|e| SyncError::Compile {
                        domain: item.domain.into(),
                        reason: format!(
                            "Container validation failed for artifact '{}': {e}",
                            item.sha256
                        ),
                    })?;
                }
                None => {
                    velda_container::decode_and_validate(&raw_wasm, item.limits).map_err(|e| {
                        SyncError::Compile {
                            domain: item.domain.into(),
                            reason: format!(
                                "Custom script validation failed for artifact '{}': {e}",
                                item.sha256
                            ),
                        }
                    })?;
                }
            }

            if !wasm_path.exists() {
                post_sync::write_atomic(&wasm_path, &raw_wasm)?;
            }
        }

        Ok(())
    }
}

#[inline]
fn domain_load_rank(name: &str) -> u8 {
    match name {
        "listeners" => 0,
        "upstreams" | "containers" | "ai" => 1,
        "tls" => 2,
        "etp" => 3,
        "routes" => 4,
        "plugins" => 6,
        _ => 5,
    }
}
