#[cfg(feature = "bench-harness")]
pub mod bench_harness;
pub mod bitfield;
pub mod clock;
pub mod context;
pub mod endpoint;
pub mod hardware;
pub mod l4;
pub mod l7;
pub mod lifecycle;
pub mod lut;
pub mod memory;
pub mod protocol;
pub mod provenance;
pub mod request_id;
pub mod streaming;
pub mod worker;

pub use memory::header::{
    HeaderKey, HeaderWorkspace, TAG_BYPASS_BIT, TAG_BYTE_BYPASS_BIT, fold_tag_hash7, header_key,
};

pub use lut::{HttpMethod, PipeKind, Reason, ReasonSpec, UaFamily, UaOs, WireProtocol};
pub use protocol::ProtocolFamily;
pub use streaming::StreamingMode;

pub use l4::request::{L4Request, TransportProtocol};
pub use l4::response::{L4Action, L4Response};
pub use l7::Body;
pub use l7::request::L7Request;
pub use l7::response::L7Response;

pub use context::{
    MAX_CONTAINER_TARGETS, MAX_ETP_TARGETS, MAX_UPSTREAM_TARGETS, RequestContext, RequestState,
    TARGET_CONTAINER_BIT, TARGET_INDEX_MASK, TARGET_KIND_CONTAINER, TARGET_KIND_ETP,
    TARGET_KIND_MASK, TARGET_KIND_UPSTREAM, UNASSIGNED_UPSTREAM_ID, UNMATCHED_ROUTE_ID,
    container_target_id, container_target_index, etp_target_id, etp_target_index, fnv1a_hash_32,
    is_container_target, is_etp_target, is_upstream_target, ja4_fingerprint_id,
    ja4_fingerprint_id_bytes, target_index, upstream_target_id,
};

pub use lifecycle::{Action, HookPhase, Phase};

pub use endpoint::Endpoint;
pub use provenance::Provenance;
pub use worker::{
    LaneTaskLoad, WorkerHeartbeats, create_lane_task_load, register_task_weight,
    select_lightest_lane, try_register_task_weight, unregister_task_weight,
};
