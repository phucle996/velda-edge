use std::time::Duration;

use tokio::sync::watch;
use velda_core::worker::{
    WorkerId, WorkerLaneContext, WorkerRole, WorkerState, global_worker_registry,
    pin_current_thread_to_core, set_worker_lane_context,
};
use velda_ingress::{IngressBinding, ShardContext, run_ingress_shard};
use velda_plugin::{TaskHandle, TrafficHandleSlot};

use crate::error::EdgeError;
use crate::pipeline::{build_tcp_pipeline_runner, build_udp_pipeline_runner};
use crate::runtime::SharedRuntime;

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_frontline_worker(
    lane_ctx: WorkerLaneContext,
    cpu_pinning: bool,
    shard_ctx: ShardContext,
    initial_bindings: Vec<IngressBinding>,
    shared_runtime: SharedRuntime,
    shadow_handle: TaskHandle,
    traffic_handle_tx: tokio::sync::oneshot::Sender<tokio::runtime::Handle>,
    traffic_slot: TrafficHandleSlot,
    shutdown: watch::Receiver<bool>,
) -> Result<std::thread::JoinHandle<()>, EdgeError> {
    let worker_id = lane_ctx.core_lane;
    let core_id = lane_ctx.core_id;
    let w_id = WorkerId(worker_id as u32);
    let thread_name = format!("velda-worker-{worker_id}");

    std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || {
            set_worker_lane_context(lane_ctx);
            velda_plugin::set_core_shadow_handle(shadow_handle);
            velda_observability::sampling::state::seed_worker(worker_id);
            let reg = global_worker_registry();

            if cpu_pinning {
                if pin_current_thread_to_core(core_id) {
                    tracing::info!(
                        worker = worker_id,
                        core = core_id,
                        "Worker thread affined to dedicated CPU core"
                    );
                } else {
                    tracing::warn!(
                        worker = worker_id,
                        core = core_id,
                        "Failed to set thread affinity for worker thread"
                    );
                }
            }

            reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Running);

            {
                let initial_rt = shared_runtime.load();
                for cp in &initial_rt.plugins.custom_plugins {
                    if let Err(e) = cp.prewarm_current_core() {
                        tracing::warn!(
                            worker = worker_id,
                            error = %e,
                            "Failed to prewarm custom Wasm plugin slots on core"
                        );
                    }
                }
            }

            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .event_interval(61)
                .thread_stack_size(1024 * 1024)
                .build()
                .expect("Failed to build worker current_thread Tokio runtime");

            let _ = traffic_slot.set(rt.handle().clone());
            let _ = traffic_handle_tx.send(rt.handle().clone());

            rt.block_on(async move {
                let rt_tcp = shared_runtime.clone();
                let tcp_dispatcher = move |listener_id: &str| {
                    let runner = build_tcp_pipeline_runner(listener_id, rt_tcp.clone());
                    move |conn| runner(conn)
                };

                let rt_udp = shared_runtime;
                let udp_dispatcher = move |listener_id: &str| {
                    let runner = build_udp_pipeline_runner(listener_id, rt_udp.clone());
                    move |id, sock, dgram| runner(id, sock, dgram)
                };

                if let Err(e) = run_ingress_shard(
                    shard_ctx,
                    initial_bindings,
                    shutdown,
                    tcp_dispatcher,
                    udp_dispatcher,
                )
                .await
                {
                    tracing::error!(
                        worker = worker_id,
                        error = %e,
                        "Ingress shard encountered error"
                    );
                }
                reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Draining);
                let remaining = super::drain::drain_worker_inflight(Duration::from_secs(15)).await;
                if remaining > 0 {
                    tracing::warn!(
                        worker = worker_id,
                        remaining,
                        "Graceful drain timeout reached with requests still in flight"
                    );
                }
            });

            reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Stopped);
        })
        .map_err(|e| EdgeError::Internal(format!("Failed to spawn worker thread {worker_id}: {e}")))
}
