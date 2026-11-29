//! Velda Plugin Engine and Edge Extensions (`velda-plugin`).
//!
//! Provides extensible edge capabilities divided strictly across canonical pipeline phases:
//! - **Traffic Phase Plugins**: Evaluated linearly within the request pipeline:
//!   - [`pre_route`]: Evaluated immediately after downstream L7 decode, before route lookup.
//!   - [`pre_upstream`]: Evaluated after route and endpoint selection, before upstream request dispatch.
//!   - [`post_response`]: Evaluated on upstream responses before downstream frame encoding.
//! - **Background Plugins**:
//!   - [`background`]: Executed on Shadow Logistics Worker runtimes isolated from Data Plane workers
//!     (e.g., Prometheus Exporter, Health Probes).

pub mod background;
pub mod capability;
pub mod config;
pub mod coordinator;
pub mod error;
pub mod factory;
pub mod hook;
pub mod http_cache;
pub mod plan;
pub mod post_response;
pub mod pre_route;
pub mod pre_upstream;
pub mod task;
pub mod validation;
pub(crate) mod wire_baked;

// Root exports are limited to the cross-phase orchestration surface.
// Plugin types, configs and internal state are reached through their phase module
// (e.g. `velda_plugin::pre_route::WafLitePlugin`) so the phase stays visible at call sites.
pub use background::{BackgroundPlane, BackgroundPlugin};
pub use capability::{AccessLevel, Direction, PluginCapability, SupportedProtocols};
pub use config::{OutboundTlsConfig, PluginConfig};
pub use coordinator::{
    PluginTaskState, RunningPluginTask, create_plugin_task_state, reconcile_plugin_tasks,
    shutdown_plugin_tasks,
};
pub use error::PluginError;
pub use factory::{LoadedPlugin, build_route_plugin_plan, instantiate_plugin, wire_plugin_etps};
pub use hook::{
    TrafficHandleSlot, current_worker_lane, register_traffic_runtime_handles,
    set_core_shadow_handle, set_current_worker_lane, set_supervisor_handle,
    traffic_runtime_handles, try_dispatch_shadow, try_dispatch_supervisor,
};
pub use plan::RoutePluginPlan;
pub use post_response::run_post_response_plugins;
pub use pre_route::run_pre_route_plugins;
pub use pre_upstream::{
    TARGET_UNASSIGNED, TARGETS_CANCELLED, run_pre_upstream_plugins, run_pre_upstream_plugins_async,
    target_cancel_all, target_init, target_mirror, target_pair, target_primary, target_set_mirror,
    target_set_primary,
};
pub use task::{
    Task, TaskHandle, create_task_handle, current_task_handle, select_lightest_handle, spawn_task,
    try_spawn_task, wait_tasks_idle,
};
pub use validation::*;
