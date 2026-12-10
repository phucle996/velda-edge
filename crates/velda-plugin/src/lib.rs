pub mod background;
pub mod capability;
pub mod config;
pub mod coordinator;
pub mod custom;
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

pub use background::{BackgroundPlane, BackgroundPlugin};
pub use capability::{AccessLevel, Direction, PluginCapability, SupportedProtocols};
pub use config::{OutboundTlsConfig, PluginConfig};
pub use coordinator::{
    PluginTaskState, RunningPluginTask, create_plugin_task_state, reconcile_plugin_tasks,
    shutdown_plugin_tasks,
};
pub use custom::{
    CustomContainerConfig, CustomContainerPlugin, CustomPlugin, ServerlessInvokeConfig,
    ServerlessInvokePlugin, VeldaMeta,
};
pub use error::PluginError;
pub use factory::{
    LoadedPlugin, build_route_plugin_plan, build_route_plugin_plan_phased, describe_plugin_task,
    instantiate_plugin, plan_tasks_from_configs, wire_plugin_etps,
};
pub use hook::{
    TrafficHandleSlot, current_worker_lane, register_traffic_runtime_handles,
    set_core_shadow_handle, set_current_worker_lane, set_supervisor_handle,
    traffic_runtime_handles, try_dispatch_shadow, try_dispatch_supervisor,
};
pub use plan::{
    BackgroundPhasePlan, MAX_GATEWAY_PLUGINS, MAX_PHASE_PLUGINS, PluginArena, RoutePluginPlan,
    run_post_response_plan, run_pre_route_plan, run_pre_upstream_plan,
};
pub use post_response::run_post_response_plugins;
pub use pre_route::run_pre_route_plugins;
pub use pre_upstream::{
    TARGET_UNASSIGNED, TARGETS_CANCELLED, run_pre_upstream_plugins, run_pre_upstream_plugins_async,
    target_cancel_all, target_init, target_mirror, target_pair, target_primary, target_set_mirror,
    target_set_primary,
};
pub use task::{
    MAX_TASK_WEIGHT, PluginTaskDescriptor, PluginTaskSpec, Task, TaskHandle, TaskKind, TaskPlan,
    TaskPlane, build_task_plan, compute_plugin_task_spec, create_task_handle, current_task_handle,
    plan_tasks_from_descriptors, select_lightest_handle, spawn_task, try_spawn_task,
    wait_tasks_idle,
};
pub use validation::*;
