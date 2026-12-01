//! Gateway Thread Composition Root (`gateway::wire`).
//!
//! ```text
//!   start_gateway(engine, shared_runtime, worker_count, cpu_pinning, shutdown)
//!     ├── 1. Hardware CorePartition planning & NIC hash logging
//!     ├── 2. supervisor::spawn_supervisor()  ──► SupervisorHandle (SCHED_OTHER)
//!     └── 3. Paired worker launch loop       ──► N x [Frontline, ShadowHandle]
//! ```
//!
//! Assembles the `2N + 1` worker substrate and returns monomorphized task handles (`ShadowHandle`,
//! `SupervisorHandle`) without coupling to plugins, IPC, overload sampling, or management probes.

use std::sync::{Arc, OnceLock};
use tokio::sync::watch;
use velda_core::hardware::CorePartition;
use velda_core::worker::{WorkerId, WorkerRole, WorkerState, global_worker_registry};
use velda_ingress::{IngressBinding, IngressEngine, IngressHandle, ShardContext};
use velda_plugin::TrafficHandleSlot;

use crate::error::EdgeError;
use crate::gateway::frontline::spawn_frontline_worker;
use crate::gateway::shadow::{ShadowHandle, spawn_shadow_worker};
use crate::gateway::supervisor::{SupervisorHandle, spawn_supervisor};
use crate::runtime::SharedRuntime;

/// Active gateway worker handles returned by [`start_gateway`] for external task wiring.
pub struct RunningGateway {
    pub supervisor: SupervisorHandle,
    pub shadow: Vec<ShadowHandle>,
    pub traffic_handles: Vec<TrafficHandleSlot>,
    pub engine_handle: IngressHandle,
    worker_threads: Vec<std::thread::JoinHandle<()>>,
    supervisor_driver: tokio::task::JoinHandle<()>,
}

impl RunningGateway {
    /// Awaits shutdown of all Frontline/Shadow worker threads and the Supervisor driver.
    pub async fn shutdown_and_join(self) -> Result<(), EdgeError> {
        let worker_threads = self.worker_threads;
        let join_res = tokio::task::spawn_blocking(move || {
            let mut first_err = None;
            for handle in worker_threads {
                if let Err(e) = handle.join() {
                    tracing::error!("Worker thread panicked: {:?}", e);
                    if first_err.is_none() {
                        first_err = Some(EdgeError::Internal("Worker thread panicked".into()));
                    }
                }
            }
            first_err
        })
        .await;

        if let Ok(Some(err)) = join_res {
            return Err(err);
        }

        let _ = self.supervisor_driver.await;
        tracing::info!("Velda Edge Data Plane stopped cleanly across all workers.");
        Ok(())
    }
}

/// Starts the symmetrical `2N + 1` gateway thread architecture and returns worker task handles.
pub fn start_gateway(
    engine: IngressEngine,
    shared_runtime: SharedRuntime,
    worker_count: usize,
    cpu_pinning: bool,
    shutdown: watch::Receiver<bool>,
) -> Result<RunningGateway, EdgeError> {
    let worker_count = worker_count.max(1);
    let allowed_cores = velda_core::worker::get_allowed_cores();

    let partition = CorePartition::plan(&allowed_cores);
    tracing::info!(
        traffic_cores = ?partition.traffic_cores,
        total_cores = partition.traffic_cores.len(),
        "Established zero-waste hardware core partition (all-worker balanced sharding)"
    );
    let nic = &velda_core::hardware::global_hardware_topology().nic;
    tracing::info!(
        ingress_hash = ?nic.authority,
        verified_interfaces = nic.verified_interfaces,
        rx_queues = nic.rx_queues,
        reason = nic.reason,
        "NIC ingress hash authority resolved (hardware RSS only when proven, else kernel software hash)"
    );

    let (initial_bindings, engine_handle, shard_contexts): (
        Vec<IngressBinding>,
        IngressHandle,
        Vec<ShardContext>,
    ) = engine.split_shards(worker_count);
    let (supervisor, supervisor_driver) = spawn_supervisor(shutdown.clone());

    let pair_count = shard_contexts.len();
    let mut worker_threads = Vec::with_capacity(pair_count * 2);
    let mut traffic_handles = Vec::with_capacity(pair_count);
    let mut shadow = Vec::with_capacity(pair_count);
    let registry = global_worker_registry();

    // Register all traffic worker cores upfront so NIC RSS affinity checks observe full core maps.
    for wid in 0..pair_count {
        let core = partition.traffic_cores[wid % partition.traffic_cores.len()];
        registry.register(
            WorkerId(wid as u32),
            core,
            WorkerRole::Traffic,
            format!("velda-worker-{wid}"),
        );
    }

    for (worker_id, shard_ctx) in shard_contexts.into_iter().enumerate() {
        let core_id = partition.traffic_cores[worker_id % partition.traffic_cores.len()];
        let w_id = WorkerId(worker_id as u32);

        registry.register(
            w_id,
            core_id,
            WorkerRole::Shadow,
            format!("velda-shadow-{worker_id}"),
        );

        let (traffic_handle_tx, traffic_handle_rx) = tokio::sync::oneshot::channel();
        let traffic_slot = Arc::new(OnceLock::new());
        let (shadow_handle, shadow_join) = spawn_shadow_worker(
            worker_id,
            core_id,
            cpu_pinning,
            shared_runtime.clone(),
            shutdown.clone(),
            traffic_handle_rx,
        );
        registry.set_state(w_id, WorkerRole::Shadow, WorkerState::Running);
        worker_threads.push(shadow_join);

        let frontline_join = spawn_frontline_worker(
            worker_id,
            core_id,
            cpu_pinning,
            shard_ctx,
            initial_bindings.clone(),
            shared_runtime.clone(),
            shadow_handle.clone(),
            traffic_handle_tx,
            Arc::clone(&traffic_slot),
            shutdown.clone(),
        )?;
        worker_threads.push(frontline_join);
        traffic_handles.push(traffic_slot);
        shadow.push(shadow_handle);
    }

    Ok(RunningGateway {
        supervisor,
        shadow,
        traffic_handles,
        engine_handle,
        worker_threads,
        supervisor_driver,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Runtime, new_shared_runtime};

    #[tokio::test]
    async fn test_shadow_worker_0_lifecycle_and_reload() {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let initial_rt = Runtime::empty();
        let shared = new_shared_runtime(initial_rt);
        let (traffic_tx, traffic_rx) = tokio::sync::oneshot::channel();
        let _ = traffic_tx.send(tokio::runtime::Handle::current());

        let (shadow_handle, join_handle) =
            spawn_shadow_worker(0, 0, false, shared.clone(), shutdown_rx, traffic_rx);
        assert_eq!(
            shadow_handle
                .load
                .active_tasks
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );

        let mut new_rt = Runtime::empty();
        new_rt.revision = 2;
        shared.store(Arc::new(new_rt));
        crate::reload::notify_reload(2);

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = shutdown_tx.send(true);

        let res = tokio::task::spawn_blocking(move || join_handle.join()).await;
        assert!(res.is_ok());
    }
}
