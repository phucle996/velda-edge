pub mod error;
pub mod host;
#[cfg(target_arch = "x86_64")]
pub mod jit_x86_64;
pub mod limits;
pub mod memory;
pub mod meta;
pub mod runtime;
pub mod seal;
pub mod validator;
pub mod vm;
pub mod wasm;

pub use error::{ContainerError, ContainerTrap};
pub use host::{ContainerHostCtx, ContainerTelemetry};
pub use limits::{
    ContainerLimits, DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES, DEFAULT_FUEL_LIMIT,
    DEFAULT_HEAP_BYTES, DEFAULT_LOG_BYTES, DEFAULT_RODATA_BYTES, DEFAULT_STACK_BYTES,
    MAX_CALL_DEPTH, MAX_CODE_BYTES, MAX_FUEL_LIMIT, MAX_HEAP_BYTES, MAX_LOG_BYTES,
    MAX_RODATA_BYTES, MAX_STACK_BYTES, MAX_WASM_BINARY_BYTES, MAX_WASM_MEMORY_PAGES,
    MIN_CALL_DEPTH, MIN_CODE_BYTES, MIN_FUEL_LIMIT, MIN_HEAP_BYTES, MIN_RODATA_BYTES,
    MIN_STACK_BYTES, WASM_PAGE_SIZE,
};
pub use memory::ContainerArena;
pub use meta::{
    BodyMode, HeaderMode, MAX_BODY_CLONE_BYTES, MAX_HEADER_CLONE_BYTES, VELDA_ABI_VERSION,
    VELDA_META_MAGIC, VELDA_META_SECTION, VeldaMeta, embed_velda_meta_section, push_uleb128,
};
pub use runtime::{
    ACTION_CONTINUE, ACTION_REJECT, ACTION_RESPOND, CTX_HEADER_LEN, ContainerFailMode,
    ContainerImage, ContainerInstance, ContainerOutcome, ContainerSliceRun, ExecBackend,
    META_SCRATCH_LEN, MIN_MUT_LOG_LEN, OP_BODY_SET, OP_HEADER_DEL, OP_HEADER_SET, OP_REJECT,
    OP_RESPOND, OP_SET_STATUS, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM,
    RequestInput, SliceStep,
};
pub use seal::{
    BakedEnvTable, EDGE_ENC_PREFIX, ENV_FLAG_PLAIN, ENV_FLAG_SECRET, seal_edge_secret,
    unseal_edge_secret, wipe_bytes,
};
pub use validator::{BranchTarget, Op, ValidatedFunc, ValidatedModule, decode_and_validate};
pub use wasm::{DecodedWasm, HostFuncId, ValType, decode_wasm};
