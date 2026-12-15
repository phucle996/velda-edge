use std::sync::{Arc, OnceLock};
use tokio::sync::watch;
use velda_core::hardware::{CorePartition, L3LanePlan};
use velda_core::worker::{
    WorkerId, WorkerLaneContext, WorkerRole, WorkerState, global_worker_registry,
};
use velda_ingress::{IngressBinding, IngressEngine, IngressHandle, ShardContext};
use velda_plugin::TrafficHandleSlot;

use crate::app::gateway::frontline::spawn_frontline_worker;
use crate::app::gateway::shadow::{ShadowHandle, spawn_shadow_worker};
use crate::app::gateway::supervisor::{SupervisorHandle, spawn_supervisor};
use crate::error::EdgeError;
use crate::runtime::SharedRuntime;

pub struct RunningGateway {
    pub supervisor: SupervisorHandle,
    pub shadow: Vec<ShadowHandle>,
    pub traffic_handles: Vec<TrafficHandleSlot>,
    pub engine_handle: IngressHandle,
    frontline_threads: Vec<std::thread::JoinHandle<()>>,
    shadow_threads: Vec<std::thread::JoinHandle<()>>,
    shadow_shutdown_tx: watch::Sender<bool>,
    supervisor_driver: tokio::task::JoinHandle<()>,
}

impl RunningGateway {
    pub async fn shutdown_and_join(self) -> Result<(), EdgeError> {
        let frontline_threads = self.frontline_threads;
        let shadow_threads = self.shadow_threads;
        let shadow_shutdown_tx = self.shadow_shutdown_tx;
        let join_res = tokio::task::spawn_blocking(move || {
            let mut first_err = None;
            for handle in frontline_threads {
                if let Err(e) = handle.join() {
                    tracing::error!("Frontline worker thread panicked: {:?}", e);
                    if first_err.is_none() {
                        first_err = Some(EdgeError::Internal("Worker thread panicked".into()));
                    }
                }
            }
            // Release shadow workers only after all frontline workers finished draining in-flight
            // requests so shadow-owned ETP/background reactors stay alive during drain.
            let _ = shadow_shutdown_tx.send(true);
            for handle in shadow_threads {
                if let Err(e) = handle.join() {
                    tracing::error!("Shadow worker thread panicked: {:?}", e);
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

pub fn start_gateway(
    engine: IngressEngine,
    shared_runtime: SharedRuntime,
    worker_count: usize,
    cpu_pinning: bool,
    partition: &CorePartition,
    etp_lane_plan: &L3LanePlan,
    shutdown: watch::Receiver<bool>,
) -> Result<RunningGateway, EdgeError> {
    let worker_count = worker_count.max(1);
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
    super::drain::init_worker_drain(pair_count);
    let (shadow_shutdown_tx, shadow_shutdown_rx) = watch::channel(false);
    tracing::info!(
        l3_domains = etp_lane_plan.l3_domains,
        etp_lanes = etp_lane_plan.total_lanes,
        compute_cores = etp_lane_plan.compute_core_count,
        workers = pair_count,
        "Planned L3-aligned linear ETP lanes (ceil(cores_in_l3 / 8))"
    );
    let mut frontline_threads = Vec::with_capacity(pair_count);
    let mut shadow_threads = Vec::with_capacity(pair_count);
    let mut traffic_handles = Vec::with_capacity(pair_count);
    let mut shadow = Vec::with_capacity(pair_count);
    let registry = global_worker_registry();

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

        let lane_ctx = WorkerLaneContext {
            core_lane: worker_id,
            core_id,
            l3_domain: etp_lane_plan.worker_l3_domain[worker_id],
            l3_lane: etp_lane_plan.worker_lane[worker_id],
            is_l3_lane_leader: etp_lane_plan.worker_is_lane_leader[worker_id],
            core_role: etp_lane_plan.worker_role[worker_id],
        };
        let (traffic_handle_tx, traffic_handle_rx) = tokio::sync::oneshot::channel();
        let traffic_slot = Arc::new(OnceLock::new());
        let (shadow_handle, shadow_join) = spawn_shadow_worker(
            lane_ctx,
            cpu_pinning,
            shared_runtime.clone(),
            shadow_shutdown_rx.clone(),
            traffic_handle_rx,
        );
        registry.set_state(w_id, WorkerRole::Shadow, WorkerState::Running);
        shadow_threads.push(shadow_join);

        let frontline_join = spawn_frontline_worker(
            lane_ctx,
            cpu_pinning,
            shard_ctx,
            initial_bindings.clone(),
            shared_runtime.clone(),
            shadow_handle.clone(),
            traffic_handle_tx,
            Arc::clone(&traffic_slot),
            shutdown.clone(),
        )?;
        frontline_threads.push(frontline_join);
        traffic_handles.push(traffic_slot);
        shadow.push(shadow_handle);
    }

    Ok(RunningGateway {
        supervisor,
        shadow,
        traffic_handles,
        engine_handle,
        frontline_threads,
        shadow_threads,
        shadow_shutdown_tx,
        supervisor_driver,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Runtime, new_shared_runtime};

    #[tokio::test]
    async fn shadow_worker_lifecycle() {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let initial_rt = Runtime::empty();
        let shared = new_shared_runtime(initial_rt);
        let (traffic_tx, traffic_rx) = tokio::sync::oneshot::channel();
        let _ = traffic_tx.send(tokio::runtime::Handle::current());

        let (shadow_handle, join_handle) = spawn_shadow_worker(
            WorkerLaneContext {
                core_lane: 0,
                core_id: 0,
                l3_domain: 0,
                l3_lane: 0,
                is_l3_lane_leader: true,
                core_role: velda_core::worker::CORE_ROLE_HYBRID,
            },
            false,
            shared.clone(),
            shutdown_rx,
            traffic_rx,
        );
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
        crate::app::reload::notify_reload(2);

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = shutdown_tx.send(true);

        let res = tokio::task::spawn_blocking(move || join_handle.join()).await;
        assert!(res.is_ok());
    }
}
