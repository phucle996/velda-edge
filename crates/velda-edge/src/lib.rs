//! Crate `velda-edge`
//!
//! Composition root and lifecycle owner of the Velda Edge Data Plane.
//!
//! Architected as an ultra-thin supervisor:
//! - [`bootstrap`]: Cold-start initialization, component assembly, and supervisor loop.
//! - [`config`]: Configuration paths, options, and LKG binary artifact loaders.
//! - [`gateway`]: Symmetrical worker thread substrate (`Frontline`, `Shadow`, `Supervisor`) and task handles.
//! - [`ipc`]: Unix Domain Socket hot-reload notification listener wired to Supervisor.
//! - [`overload`]: Periodic host/container memory saturation monitor wired to Supervisor.
//! - [`pipeline`]: Streaming protocol ingress pipelines (HTTP/1, HTTP/2, HTTP/3, gRPC, TCP, UDP).
//! - [`profile`]: Node-local hardware sizing and tuning profile.
//! - [`reload`]: Hot-reload orchestration and atomic runtime swapping.
//! - [`runtime`]: In-memory request serving runtime snapshot (Router, Upstreams, TLS, Pipelines).
//! - [`upstream`]: Upstream dispatchers, connection reuse pools, and load balancing table.
//!
//! `velda-edge` does NOT process network requests directly; request handling
//! is owned by `velda-ingress`, `velda-sock`, and downstream protocol crates.

pub mod banner;
pub mod bootstrap;
pub mod config;
pub mod error;
pub mod gateway;
pub mod ipc;
pub mod overload;
pub mod pipeline;
pub mod profile;
pub mod reload;
pub mod runtime;
pub mod upstream;

pub use banner::{format_startup_banner, print_startup_banner};
pub use bootstrap::{EdgeSupervisor, bootstrap};
pub use config::EdgeConfig;
pub use error::EdgeError;
pub use gateway::{RunningGateway, ShadowHandle, SupervisorHandle, start_gateway};
pub use profile::{RuntimeProfile, resolve_runtime_profile};
pub use reload::{ReloadOutcome, apply_reload, load_initial_runtime};
pub use runtime::{Runtime, RuntimeConfig, SharedRuntime, new_shared_runtime};
pub use velda_core::hardware::{
    HardwareTopology, global_hardware_topology, set_current_thread_idle_priority,
};
pub use velda_core::worker::{get_allowed_cores, pin_current_thread_to_core};
