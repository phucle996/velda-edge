pub mod error;
pub mod etp;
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
pub use etp::{
    BakedEtpTable, ETP_ERR_BUDGET_EXCEEDED, ETP_ERR_DISABLED, ETP_ERR_INTERNAL,
    ETP_ERR_INVALID_BINDING, ETP_ERR_INVALID_MEMORY, ETP_ERR_MALFORMED_REQUEST,
    ETP_ERR_OUTPUT_TOO_SMALL, ETP_STATUS_BACKEND_ERROR, ETP_STATUS_INVALID_REQUEST,
    ETP_STATUS_NOT_FOUND, ETP_STATUS_OK, ETP_STATUS_PERMISSION_DENIED, ETP_STATUS_TIMEOUT,
    ETP_STATUS_UNAVAILABLE, ETP_VERB_DEL, ETP_VERB_DEL_OBJECT, ETP_VERB_EXEC, ETP_VERB_EXPIRE,
    ETP_VERB_GET, ETP_VERB_GET_OBJECT, ETP_VERB_HEAD_OBJECT, ETP_VERB_HGET, ETP_VERB_HSET,
    ETP_VERB_HTTP_DELETE, ETP_VERB_HTTP_GET, ETP_VERB_HTTP_PATCH, ETP_VERB_HTTP_POST,
    ETP_VERB_HTTP_PUT, ETP_VERB_INCR, ETP_VERB_INVOKE, ETP_VERB_PRODUCE, ETP_VERB_PUBLISH,
    ETP_VERB_PUT_OBJECT, ETP_VERB_QUERY, ETP_VERB_RAW, ETP_VERB_REQUEST, ETP_VERB_SET,
    ETP_VERB_TX_BEGIN, ETP_VERB_TX_COMMIT, ETP_VERB_TX_ROLLBACK, EtpRequestView, EtpResponseView,
    MAX_ETP_BINDINGS, MAX_ETP_REQUEST_BYTES, MAX_ETP_RESPONSE_BYTES, PendingEtpCall,
    decode_etp_request, decode_etp_response, encode_etp_request, encode_etp_response,
};
pub use host::{ContainerHostCtx, ContainerTelemetry, HostDispatch};
pub use limits::{
    ContainerLimits, DEFAULT_CALL_DEPTH, DEFAULT_CODE_BYTES, DEFAULT_ETP_CALLS, DEFAULT_FUEL_LIMIT,
    DEFAULT_HEAP_BYTES, DEFAULT_LOG_BYTES, DEFAULT_RODATA_BYTES, DEFAULT_STACK_BYTES,
    MAX_CALL_DEPTH, MAX_CODE_BYTES, MAX_ETP_CALLS, MAX_FUEL_LIMIT, MAX_HEAP_BYTES, MAX_LOG_BYTES,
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
    RequestInput, SliceStart, SliceStep,
};
pub use seal::{BakedEnvTable, EDGE_ENC_PREFIX, unseal_edge_secret, wipe_bytes};
pub use validator::{
    BranchTarget, Op, ValidatedFunc, ValidatedModule, decode_and_validate,
    decode_and_validate_serverless,
};
pub use wasm::{DecodedWasm, HostFuncId, ValType, decode_wasm};
