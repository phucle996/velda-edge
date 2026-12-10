use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub mod config;
pub mod plugin;

pub use config::{
    CustomContainerConfig, CustomFailMode, DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES,
    DEFAULT_FUEL_LIMIT, DEFAULT_HEAP_BYTES, DEFAULT_LOG_BYTES, DEFAULT_RODATA_BYTES,
    DEFAULT_STACK_BYTES, MAX_CALL_DEPTH, MAX_CODE_BYTES, MAX_FUEL_LIMIT, MAX_HEAP_BYTES,
    MAX_LOG_BYTES, MAX_RODATA_BYTES, MAX_STACK_BYTES, MIN_CALL_DEPTH, MIN_CODE_BYTES,
    MIN_FUEL_LIMIT, MIN_HEAP_BYTES, MIN_RODATA_BYTES, MIN_STACK_BYTES, is_valid_sha256_hex,
    validate_custom_container_config,
};
pub use plugin::CustomContainerPlugin;
pub use velda_container::{
    ACTION_CONTINUE, ACTION_REJECT, ACTION_RESPOND, BodyMode, CTX_HEADER_LEN, ContainerLimits,
    ContainerOutcome, HeaderMode, MAX_BODY_CLONE_BYTES, MAX_HEADER_CLONE_BYTES,
    MAX_WASM_BINARY_BYTES, META_SCRATCH_LEN, MIN_MUT_LOG_LEN, OP_BODY_SET, OP_HEADER_DEL,
    OP_HEADER_SET, OP_REJECT, OP_RESPOND, OP_SET_STATUS, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE,
    PHASE_PRE_UPSTREAM, VELDA_ABI_VERSION, VELDA_META_MAGIC, VELDA_META_SECTION, ValidatedModule,
    VeldaMeta, decode_and_validate, embed_velda_meta_section,
};

static ARTIFACTS_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

pub fn set_artifacts_dir(dir: impl Into<PathBuf>) {
    if let Ok(mut guard) = ARTIFACTS_DIR.write() {
        *guard = Some(dir.into());
    }
}

pub fn artifacts_dir() -> PathBuf {
    if let Ok(guard) = ARTIFACTS_DIR.read()
        && let Some(ref p) = *guard
    {
        return p.clone();
    }
    if let Ok(storage) = std::env::var("VELDA_STORAGE_DIR") {
        return PathBuf::from(storage).join("artifacts");
    }
    PathBuf::from("/var/lib/velda/artifacts")
}

pub fn instantiate(
    config: &crate::config::PluginConfig,
) -> Result<Arc<CustomContainerPlugin>, crate::error::PluginError> {
    let dir = artifacts_dir();
    Ok(Arc::new(CustomContainerPlugin::from_config_with_dir(
        config, &dir,
    )?))
}
