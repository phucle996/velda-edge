//! Shadow Logistics Worker Pool (`gateway::shadow`).
//!
//! ```text
//!   Caller / Plugin / Hot-Path
//!     └─► velda_plugin::spawn_task / try_spawn_task (&shadow, Task<F>) ──► rt_handle.spawn (SCHED_IDLE)
//!                                                                                │
//!   velda-shadow-{i} (SCHED_IDLE, pinned to same Core i) ◄───────────────────────┘
//!     ├─► log_flush_interval (100 ms): drain core-local SPSC telemetry ring into SubPool
//!     ├─► prewarm_interval   (2 s): slab maintenance, active upstream probes, prewarm_lane
//!     │                             (passes traffic_handle explicitly to H2/H3/gRPC drivers)
//!     └─► Worker 0 singleton: global_discovery_scheduler tick (1 s)
//! ```
//!
//! Exposes monomorphized [`ShadowHandle`] directly over the thread's Tokio runtime handle
//! (zero intermediate SPSC/mpsc task channels, zero `dyn Future` boxing).

use tokio::sync::watch;
use velda_core::hardware::set_current_thread_idle_priority;
use velda_core::worker::pin_current_thread_to_core;
use velda_plugin::TaskHandle;

use crate::runtime::SharedRuntime;

/// Non-blocking monomorphized task dispatch handle targeting a core's Shadow Worker (`SCHED_IDLE`).
pub type ShadowHandle = TaskHandle;

/// Maximum concurrent one-shot hot-path tasks permitted on a single core's Shadow Worker.
const SHADOW_MAX_HOTPATH_TASKS: u32 = 1024;

/// Spawns a dedicated Shadow Logistics Worker thread (`velda-shadow-{worker_id}`) pinned to `core_id`.
///
/// Synchronously captures the Shadow Worker's Tokio runtime [`Handle`](tokio::runtime::Handle)
/// during cold start so the returned [`ShadowHandle`] is immediately ready for callers without
/// channel startup races.
pub fn spawn_shadow_worker(
    worker_id: usize,
    core_id: usize,
    cpu_pinning: bool,
    shared_runtime: SharedRuntime,
    mut shutdown: watch::Receiver<bool>,
    traffic_handle_rx: tokio::sync::oneshot::Receiver<tokio::runtime::Handle>,
) -> (ShadowHandle, std::thread::JoinHandle<()>) {
    let (init_tx, init_rx) = std::sync::mpsc::sync_channel(1);
    let (handle_slot_tx, handle_slot_rx) = std::sync::mpsc::sync_channel::<ShadowHandle>(1);

    let join_handle = std::thread::Builder::new()
        .name(format!("velda-shadow-{worker_id}"))
        .spawn(move || {
            velda_connection_pool::set_current_thread_lane(worker_id);
            velda_observability::set_current_worker_lane(worker_id);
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

                // Initial upstream connection pre-warming and core-local buffer pool maintenance
                {
                    let rt_snap = shared_runtime.load();
                    rt_snap.buffer_pool.maintain_lane(worker_id);
                    let upstreams = rt_snap.upstreams.clone();
                    let seed = (velda_core::clock::coarse_sec() as u32)
                        .wrapping_mul(2654435761)
                        .wrapping_add(worker_id as u32);
                    upstreams
                        .check_active_health(worker_id, seed, heal_sock.as_ref())
                        .await;
                    if !*shutdown.borrow() {
                        upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                    }
                }

                let mut reload_rx = crate::reload::get_reload_receiver();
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
                        }

                        _ = prewarm_interval.tick() => {
                            let rt_snap = shared_runtime.load();
                            rt_snap.buffer_pool.maintain_lane(worker_id);

                            let upstreams = rt_snap.upstreams.clone();
                            let seed = (velda_core::clock::coarse_sec() as u32)
                                .wrapping_mul(2654435761)
                                .wrapping_add(worker_id as u32);
                            upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                            if !*shutdown.borrow() {
                                upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
                            }
                        }

                        res = reload_rx.changed() => {
                            if res.is_ok() {
                                let current_rt = shared_runtime.load();
                                current_rt.buffer_pool.maintain_lane(worker_id);
                                let upstreams = current_rt.upstreams.clone();
                                let seed = (velda_core::clock::coarse_sec() as u32)
                                    .wrapping_mul(2654435761)
                                    .wrapping_add(worker_id as u32);
                                upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                                if !*shutdown.borrow() {
                                    upstreams.prewarm_lane(worker_id, traffic_handle.as_ref()).await;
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

                if let Some(t) = disc_task {
                    let _ = tokio::time::timeout(std::time::Duration::from_millis(200), t).await;
                }
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(650),
                    velda_plugin::wait_tasks_idle(&shadow_handle),
                )
                .await;
                velda_sock::socket::global_socket_manager()
                    .release_shadow_udp(&format!("shadow_probe_worker_{worker_id}"));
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
