use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub mod config;
pub mod engine;
pub mod meta;
pub mod plugin;

pub use config::{
    CustomFailMode, CustomWasmConfig, DEFAULT_FUEL_LIMIT, MAX_FUEL_LIMIT, MIN_FUEL_LIMIT,
    is_valid_sha256_hex, validate_custom_wasm_config,
};
pub use engine::{
    ACTION_CONTINUE, ACTION_REJECT, ACTION_RESPOND, CTX_HEADER_LEN, CWASM_HEADER_LEN, CWASM_MAGIC,
    ExecutionOutcome, META_SCRATCH_LEN, MIN_MUT_LOG_LEN, OP_BODY_SET, OP_HEADER_DEL, OP_HEADER_SET,
    OP_REJECT, OP_RESPOND, OP_SET_STATUS, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM,
    aot_engine, current_arch_tag, load_vldc_bytes, load_vldc_file, precompile_wasm_to_vldc,
};
pub use meta::{
    BodyMode, HeaderMode, MAX_BODY_CLONE_BYTES, MAX_HEADER_CLONE_BYTES, MAX_WASM_BINARY_BYTES,
    VELDA_ABI_VERSION, VELDA_META_MAGIC, VELDA_META_SECTION, ValidatedWasm, VeldaMeta,
    embed_velda_meta_section, validate_wasm_binary,
};
pub use plugin::CustomWasmPlugin;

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
) -> Result<Arc<CustomWasmPlugin>, crate::error::PluginError> {
    let dir = artifacts_dir();
    Ok(Arc::new(CustomWasmPlugin::from_config_with_dir(
        config, &dir,
    )?))
}
