use tokio::sync::watch;
use velda_core::hardware::set_current_thread_idle_priority;
use velda_core::worker::{WorkerLaneContext, pin_current_thread_to_core, set_worker_lane_context};
use velda_plugin::TaskHandle;

use crate::runtime::SharedRuntime;

pub type ShadowHandle = TaskHandle;

const SHADOW_MAX_HOTPATH_TASKS: u32 = 1024;

pub(super) fn spawn_shadow_worker(
    lane_ctx: WorkerLaneContext,
    cpu_pinning: bool,
    shared_runtime: SharedRuntime,
    mut shutdown: watch::Receiver<bool>,
    traffic_handle_rx: tokio::sync::oneshot::Receiver<tokio::runtime::Handle>,
) -> (ShadowHandle, std::thread::JoinHandle<()>) {
    let worker_id = lane_ctx.core_lane;
    let core_id = lane_ctx.core_id;
    let etp_lane = lane_ctx.l3_lane;
    let is_etp_lane_leader = lane_ctx.is_l3_lane_leader;
    let (init_tx, init_rx) = std::sync::mpsc::sync_channel(1);
    let (handle_slot_tx, handle_slot_rx) = std::sync::mpsc::sync_channel::<ShadowHandle>(1);

    let join_handle = std::thread::Builder::new()
        .name(format!("velda-shadow-{worker_id}"))
        .spawn(move || {
            set_worker_lane_context(lane_ctx);
            if cpu_pinning {
                let _ = pin_current_thread_to_core(core_id);
            }
            set_current_thread_idle_priority();

            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .event_interval(31)
                .thread_stack_size(1024 * 1024)
                .build()
                .expect("Failed to build shadow worker Tokio runtime");

            let _ = init_tx.send(rt.handle().clone());
            let shadow_handle = handle_slot_rx
                .recv()
                .expect("Failed to receive ShadowHandle during worker boot");

            rt.block_on(async move {
                let traffic_handle = traffic_handle_rx.await.ok();
                let heal_port_be = (60000 + (worker_id as u16 & 0x3FF)).to_be();
                let heal_ip = velda_core::lut::ip::v4_to_u128(0);
                let shadow_id = format!("shadow_probe_worker_{worker_id}");
                let heal_sock = velda_sock::socket::global_socket_manager()
                    .acquire_shadow_udp(heal_ip, heal_port_be, &shadow_id)
                    .ok()
                    .and_then(|std_sock| {
                        let _ = std_sock.set_nonblocking(true);
                        tokio::net::UdpSocket::from_std(std_sock).ok()
                    });

                let mut disc_task = None;
                if worker_id == 0 {
                    let mut disc_shutdown = shutdown.clone();
                    disc_task = Some(tokio::spawn(async move {
                        let scheduler = velda_discovery::global_discovery_scheduler();
                        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
                        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                        loop {
                            tokio::select! {
                                _ = interval.tick() => {
                                    scheduler.tick().await;
                                }
                                _ = disc_shutdown.changed() => break,
                            }
                        }
                    }));
                }

                {
                    let rt_snap = shared_runtime.load();
                    if worker_id == 0 {
                        rt_snap.memory_arena.maintain_ready_reserve();
                    }
                    let upstreams = rt_snap.upstreams.clone();
                    let seed = (velda_core::clock::coarse_sec() as u32)
                        .wrapping_mul(2654435761)
                        .wrapping_add(worker_id as u32);
                    upstreams
                        .check_active_health(worker_id, seed, heal_sock.as_ref())
                        .await;
                    if !*shutdown.borrow() {
                        upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                        rt_snap.ai.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                        if is_etp_lane_leader {
                            rt_snap.etp_table.prewarm_lane(etp_lane).await;
                        }
                    }
                }

                let mut reload_rx = crate::app::reload::get_reload_receiver();
                let mut prewarm_interval =
                    tokio::time::interval(std::time::Duration::from_secs(2));
                prewarm_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                let mut log_flush_interval =
                    tokio::time::interval(std::time::Duration::from_millis(100));
                log_flush_interval
                    .set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                loop {
                    tokio::select! {
                        _ = log_flush_interval.tick() => {
                            velda_observability::global_telemetry_store().flush_lane_budget(
                                worker_id,
                                velda_observability::DEFAULT_BATCH_CAPACITY,
                                32,
                            );
                            velda_observability::global_container_log_store()
                                .flush_lane_budget(worker_id, 16);
                        }

                        _ = prewarm_interval.tick() => {
                            let rt_snap = shared_runtime.load();
                            if worker_id == 0 {
                                rt_snap.memory_arena.maintain_ready_reserve();
                            }

                            let upstreams = rt_snap.upstreams.clone();
                            upstreams.reclaim_lane(worker_id);
                            rt_snap.ai.reclaim_lane(worker_id);
                            if is_etp_lane_leader {
                                rt_snap.etp_table.reclaim_lane(etp_lane);
                                rt_snap.containers.reclaim_l3_lane(etp_lane);
                            }
                            if velda_container::needs_hot_slot_sweep(worker_id)
                                && let Some(ref handle) = traffic_handle
                            {
                                handle.spawn(async {
                                    velda_container::sweep_hot_slots_current_thread();
                                });
                            }
                            let seed = (velda_core::clock::coarse_sec() as u32)
                                .wrapping_mul(2654435761)
                                .wrapping_add(worker_id as u32);
                            upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                            if !*shutdown.borrow() {
                                upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                                rt_snap.ai.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                                if is_etp_lane_leader {
                                    rt_snap.etp_table.prewarm_lane(etp_lane).await;
                                }
                            }
                        }

                        res = reload_rx.changed() => {
                            if res.is_ok() {
                                let current_rt = shared_runtime.load();
                                if worker_id == 0 {
                                    current_rt.memory_arena.maintain_ready_reserve();
                                }
                                let upstreams = current_rt.upstreams.clone();
                                let seed = (velda_core::clock::coarse_sec() as u32)
                                    .wrapping_mul(2654435761)
                                    .wrapping_add(worker_id as u32);
                                upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                                if !*shutdown.borrow() {
                                    upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                                    current_rt.ai.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                                    if is_etp_lane_leader {
                                        current_rt.etp_table.prewarm_lane(etp_lane).await;
                                    }
                                }
                            }
                        }

                        _ = shutdown.changed() => break,
                    }
                }

                velda_observability::global_telemetry_store().flush_lane_budget(
                    worker_id,
                    velda_observability::DEFAULT_BATCH_CAPACITY,
                    16,
                );
                velda_observability::global_container_log_store()
                    .flush_lane_budget(worker_id, 16);

                if let Some(t) = disc_task {
                    let _ = tokio::time::timeout(std::time::Duration::from_millis(200), t).await;
                }
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(650),
                    velda_plugin::wait_tasks_idle(&shadow_handle),
                )
                .await;
                velda_sock::socket::global_socket_manager().release_shadow_udp(&shadow_id);
            });
        })
        .expect("Failed to spawn shadow worker thread");

    let rt_handle = init_rx
        .recv()
        .expect("Shadow worker terminated before publishing runtime handle");
    let handle = velda_plugin::create_task_handle(rt_handle, SHADOW_MAX_HOTPATH_TASKS);
    let _ = handle_slot_tx.send(handle.clone());
    (handle, join_handle)
}
