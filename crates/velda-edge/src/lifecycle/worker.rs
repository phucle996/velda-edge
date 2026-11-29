//! Dedicated Symmetrical Worker Pool & Lifecycle Manager (`lifecycle::worker`).
//!
//! Owns the instantiation, CPU core affinity pinning, and structured graceful shutdown
//! of paired Data Plane worker threads (Traffic Worker + Shadow Worker per Core).
//!
//! # Core Invariants:
//! - **Per-Core Symmetrical Pairing**: Exactly 1 Primary Traffic Worker (`SCHED_OTHER`)
//!   and 1 Shadow Logistics Worker (`SCHED_IDLE`) pinned 1:1 to each CPU core.
//! - **0% CPU Contention on Hot Path**: CFS preempts Shadow Workers instantly when
//!   traffic arrives on the Primary Traffic Worker.
//! - **Hook-Driven Architecture**: Shadow Workers provide a single core-local Hook
//!   channel. Plugins and background services register tasks directly into this Hook
//!   without arbitrary detached background task spawning.

use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use velda_core::hardware::set_current_thread_idle_priority;
use velda_core::worker::{
    CorePartition, WorkerId, WorkerRole, WorkerState, global_worker_registry,
    pin_current_thread_to_core,
};
use velda_ingress::{IngressBinding, ShardContext, run_ingress_shard};
use velda_plugin::ShadowTask;

use crate::error::EdgeError;
use crate::lifecycle::overload::DEFAULT_OVERLOAD_SAMPLE_INTERVAL;
use crate::pipeline::{build_tcp_pipeline_runner, build_udp_pipeline_runner};
use crate::runtime::SharedRuntime;

/// Running pool of active symmetrical worker threads across all hardware cores.
pub struct RunningWorkerPool {
    worker_threads: Vec<std::thread::JoinHandle<()>>,
}

impl RunningWorkerPool {
    /// Spawns the complete symmetrical worker pool (1 Primary Worker + 1 Shadow Worker per Core).
    pub fn spawn(
        mut shard_contexts: Vec<ShardContext>,
        partition: &CorePartition,
        initial_bindings: Vec<IngressBinding>,
        shared_runtime: SharedRuntime,
        cpu_pinning: bool,
        shutdown: watch::Receiver<bool>,
    ) -> Result<Self, EdgeError> {
        let worker_count = shard_contexts.len();
        let mut worker_threads = Vec::with_capacity(worker_count * 2);
        let registry = global_worker_registry();

        // Register every traffic worker's real core BEFORE any worker thread starts binding
        // sockets: `ingress_steering_cpu` needs the complete worker->core map to prove that NIC
        // hardware RSS covers all workers.
        for wid in 0..worker_count {
            let core = partition.traffic_cores[wid % partition.traffic_cores.len()];
            registry.register(
                WorkerId(wid as u32),
                core,
                WorkerRole::Traffic,
                format!("velda-worker-{wid}"),
            );
        }

        for worker_id in 0..worker_count {
            let shard_ctx = shard_contexts.remove(0);
            let core_id = partition.traffic_cores[worker_id % partition.traffic_cores.len()];
            let worker_shutdown = shutdown.clone();
            let bindings = initial_bindings.clone();
            let rt_shared = shared_runtime.clone();
            let w_id = WorkerId(worker_id as u32);

            let traffic_thread_name = format!("velda-worker-{worker_id}");
            let shadow_thread_name = format!("velda-shadow-{worker_id}");

            // Register companion shadow worker in global registry (Traffic worker registered upfront)
            registry.register(w_id, core_id, WorkerRole::Shadow, &shadow_thread_name);

            // 1. Core-local task hook & Shadow Worker (SCHED_IDLE)
            let (traffic_handle_tx, traffic_handle_rx) = tokio::sync::oneshot::channel();
            let (shadow_tx, shadow_rx) = tokio::sync::mpsc::channel(1024);
            let shadow_handle = spawn_shadow_worker(
                worker_id,
                core_id,
                cpu_pinning,
                rt_shared.clone(),
                worker_shutdown.clone(),
                shadow_rx,
                traffic_handle_rx,
            );
            registry.set_state(w_id, WorkerRole::Shadow, WorkerState::Running);
            worker_threads.push(shadow_handle);

            // 2. Primary Traffic Worker (SCHED_OTHER, pinned to same core)
            let handle = std::thread::Builder::new()
                .name(traffic_thread_name)
                .spawn(move || {
                    velda_plugin::set_core_shadow_sender(shadow_tx);
                    velda_plugin::set_current_worker_lane(worker_id);
                    velda_connection_pool::set_current_thread_lane(worker_id);
                    velda_observability::set_current_worker_lane(worker_id);
                    velda_observability::sampling::state::seed_worker(worker_id);
                    let reg = global_worker_registry();

                    if cpu_pinning {
                        let ok = pin_current_thread_to_core(core_id);
                        if ok {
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

                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .event_interval(31)
                        .thread_stack_size(1024 * 1024)
                        .build()
                        .expect("Failed to build worker current_thread Tokio runtime");

                    let _ = traffic_handle_tx.send(rt.handle().clone());

                    rt.block_on(async move {
                        let rt_tcp = rt_shared.clone();
                        let tcp_dispatcher = move |listener_id: &str| {
                            let runner = build_tcp_pipeline_runner(listener_id, rt_tcp.clone());
                            move |conn| runner(conn)
                        };

                        let rt_udp = rt_shared.clone();
                        let udp_dispatcher = move |listener_id: &str| {
                            let runner = build_udp_pipeline_runner(listener_id, rt_udp.clone());
                            move |id, sock, dgram| runner(id, sock, dgram)
                        };

                        if let Err(e) = run_ingress_shard(
                            shard_ctx,
                            bindings,
                            worker_shutdown,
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
                    });

                    reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Stopped);
                })
                .map_err(|e| {
                    EdgeError::Internal(format!("Failed to spawn worker thread {worker_id}: {e}"))
                })?;

            worker_threads.push(handle);
        }

        Ok(Self { worker_threads })
    }

    /// Awaits termination of all worker threads and ensures clean state transitions.
    pub async fn shutdown_and_join(self) -> Result<(), EdgeError> {
        let join_res = tokio::task::spawn_blocking(move || {
            let mut first_err = None;
            for handle in self.worker_threads {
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

        Ok(())
    }
}

struct WithTrafficHandle<F> {
    shutdown: watch::Receiver<bool>,
    handle: tokio::runtime::Handle,
    inner: F,
}

impl<F> std::future::Future for WithTrafficHandle<F>
where
    F: std::future::Future<Output = ()> + Unpin,
{
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if *self.shutdown.borrow() {
            return std::task::Poll::Ready(());
        }

        // Enter the Traffic Worker runtime synchronously only for this poll call;
        // never hold an EnterGuard across an `.await` boundary on the shadow runtime.
        let handle = self.handle.clone();
        let inner = &mut self.inner;
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = handle.enter();
            std::pin::Pin::new(inner).poll(cx)
        }));
        match res {
            Ok(poll_res) => poll_res,
            Err(_) => std::task::Poll::Ready(()),
        }
    }
}

/// Spawns a dedicated Shadow Logistics Worker thread pinned to `core_id`.
///
/// Drives the core-local Shadow Hook receiver and, for Worker 0, hosts process-wide
/// background plugins and system maintenance routines inside a single unified event loop.
pub fn spawn_shadow_worker(
    worker_id: usize,
    core_id: usize,
    cpu_pinning: bool,
    shared_runtime: SharedRuntime,
    mut shutdown: watch::Receiver<bool>,
    mut shadow_rx: mpsc::Receiver<ShadowTask>,
    traffic_handle_rx: tokio::sync::oneshot::Receiver<tokio::runtime::Handle>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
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

            rt.block_on(async move {
                let traffic_handle = traffic_handle_rx.await.ok();
                // Dedicated outbound client probe socket registered via Core SocketManager (SocketRole::Shadow)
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

                // Unified JoinSet for process-wide background services on Worker 0
                let mut bg_tasks = JoinSet::new();
                let mut shadow_tasks = JoinSet::new();
                let mut reload_rx = crate::reload::get_reload_receiver();
                let mut last_revision = shared_runtime.load().revision;

                // 1. Register declared background plugins assigned to this specific shadow worker lane
                let rt_guard = shared_runtime.load();
                let assigned_plugins = rt_guard.plugins.get_shadow_plugins(worker_id);
                if !assigned_plugins.is_empty() {
                    register_background_plugins(
                        &mut bg_tasks,
                        assigned_plugins,
                        shutdown.clone(),
                    );
                }

                // 2. Register Resource Overload Monitor & Centralized Discovery Scheduler (process-wide singletons on Worker 0)
                if worker_id == 0 {
                    let overload = shared_runtime.load().overload.clone();
                    let mut overload_shutdown = shutdown.clone();
                    bg_tasks.spawn(async move {
                        let mut interval = tokio::time::interval(DEFAULT_OVERLOAD_SAMPLE_INTERVAL);
                        loop {
                            tokio::select! {
                                _ = interval.tick() => {
                                    let _ = overload.sample_and_update();
                                }
                                _ = overload_shutdown.changed() => break,
                            }
                        }
                    });

                    let mut disc_shutdown = shutdown.clone();
                    bg_tasks.spawn(async move {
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
                    });
                }

                // Initial upstream connection pre-warming and core-local buffer pool maintenance on bootstrap
                {
                    let rt = shared_runtime.load();
                    rt.buffer_pool.maintain_lane(worker_id);
                    let upstreams = rt.upstreams.clone();
                    let seed = (velda_core::clock::coarse_sec() as u32)
                        .wrapping_mul(2654435761)
                        .wrapping_add(worker_id as u32);
                    upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                    if !*shutdown.borrow() {
                        if let Some(ref th) = traffic_handle {
                            WithTrafficHandle {
                                shutdown: shutdown.clone(),
                                handle: th.clone(),
                                inner: std::pin::pin!(upstreams.prewarm_lane(worker_id)),
                            }
                            .await;
                        } else {
                            upstreams.prewarm_lane(worker_id).await;
                        }
                    }
                }

                let mut prewarm_interval = tokio::time::interval(std::time::Duration::from_secs(2));
                prewarm_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                let mut log_flush_interval =
                    tokio::time::interval(std::time::Duration::from_millis(100));
                log_flush_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                // Single unified cooperative event loop
                loop {
                    tokio::select! {
                        // Drain core-local unified SPSC observability ring into sharded SubPool
                        // rotating batches (up to 32 batches or empty per 100ms tick).
                        _ = log_flush_interval.tick() => {
                            velda_observability::global_telemetry_store().flush_lane_budget(
                                worker_id,
                                velda_observability::DEFAULT_BATCH_CAPACITY,
                                32,
                            );
                        }

                        // Autonomous background upstream pre-warming & core-local buffer maintenance on SCHED_IDLE
                        _ = prewarm_interval.tick() => {
                            let rt = shared_runtime.load();
                            // Strict Core-Jailing Invariant:
                            // velda-shadow-{worker_id} exclusively maintains its own core's buffer pool inline:
                            // - Proactively commits physical memory (touches 4KB pages) into burst queue when available <= 25%
                            // - Evicts burst slabs idle > 15s back to jemalloc RSS (retaining dirty pages for next burst)
                            // Zero cross-core contention, zero task spawning (NO SPAWN).
                            // Automatically counts time using lock-free coarse clock (~0.5ns relaxed AtomicU64 load).
                            rt.buffer_pool.maintain_lane(worker_id);

                            let upstreams = rt.upstreams.clone();
                            let seed = (velda_core::clock::coarse_sec() as u32)
                                .wrapping_mul(2654435761)
                                .wrapping_add(worker_id as u32);
                            upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                            if !*shutdown.borrow() {
                                if let Some(ref th) = traffic_handle {
                                    WithTrafficHandle {
                                        shutdown: shutdown.clone(),
                                        handle: th.clone(),
                                        inner: std::pin::pin!(upstreams.prewarm_lane(worker_id)),
                                    }
                                    .await;
                                } else {
                                    upstreams.prewarm_lane(worker_id).await;
                                }
                            }
                        }

                        // Core-local Hook: receive generic task from Traffic Worker or registered plugins
                        item = shadow_rx.recv() => {
                            let Some(task) = item else { break };
                            if shadow_tasks.len() >= 1024 {
                                let _ = shadow_tasks.join_next().await;
                            }
                            if let Some(ref th) = traffic_handle {
                                shadow_tasks.spawn(WithTrafficHandle {
                                    shutdown: shutdown.clone(),
                                    handle: th.clone(),
                                    inner: task,
                                });
                            } else {
                                shadow_tasks.spawn(task);
                            }
                        }

                        // Drive active shadow tasks and reap finished tasks
                        Some(_) = shadow_tasks.join_next(), if !shadow_tasks.is_empty() => {}
                        Some(_) = bg_tasks.join_next(), if !bg_tasks.is_empty() => {}

                        // Runtime revision update: reload plugins and top up pre-warmed upstreams
                        res = reload_rx.changed() => {
                            if res.is_ok() {
                                let current_rt = shared_runtime.load();
                                if current_rt.revision != last_revision {
                                    tracing::info!(
                                        worker = worker_id,
                                        old_rev = last_revision,
                                        new_rev = current_rt.revision,
                                        "Runtime revision updated, reloading background plugins on Shadow Worker"
                                    );
                                    bg_tasks.shutdown().await;
                                    let assigned_plugins = current_rt.plugins.get_shadow_plugins(worker_id);
                                    if !assigned_plugins.is_empty() {
                                        register_background_plugins(
                                            &mut bg_tasks,
                                            assigned_plugins,
                                            shutdown.clone(),
                                        );
                                    }
                                    if worker_id == 0 {
                                        let overload = current_rt.overload.clone();
                                        let mut overload_shutdown = shutdown.clone();
                                        bg_tasks.spawn(async move {
                                            let mut interval = tokio::time::interval(DEFAULT_OVERLOAD_SAMPLE_INTERVAL);
                                            loop {
                                                tokio::select! {
                                                    _ = interval.tick() => {
                                                        let _ = overload.sample_and_update();
                                                    }
                                                    _ = overload_shutdown.changed() => break,
                                                }
                                            }
                                        });
                                    }
                                    last_revision = current_rt.revision;
                                }

                                current_rt.buffer_pool.maintain_lane(worker_id);
                                let upstreams = current_rt.upstreams.clone();
                                let seed = (velda_core::clock::coarse_sec() as u32)
                                    .wrapping_mul(2654435761)
                                    .wrapping_add(worker_id as u32);
                                upstreams.check_active_health(worker_id, seed, heal_sock.as_ref()).await;
                                if !*shutdown.borrow() {
                                    if let Some(ref th) = traffic_handle {
                                        WithTrafficHandle {
                                            shutdown: shutdown.clone(),
                                            handle: th.clone(),
                                            inner: std::pin::pin!(upstreams.prewarm_lane(worker_id)),
                                        }
                                        .await;
                                    } else {
                                        upstreams.prewarm_lane(worker_id).await;
                                    }
                                }
                            }
                        }

                        // Graceful shutdown
                        _ = shutdown.changed() => break,
                    }
                }

                // Drain any remaining observability records from this core's SPSC ring into
                // registered background exporter queues before terminating background tasks.
                velda_observability::global_telemetry_store().flush_lane_budget(
                    worker_id,
                    velda_observability::DEFAULT_BATCH_CAPACITY,
                    16,
                );

                // Allow background plugins (e.g. health_probe 503 drain, telemetry final flush) a brief
                // bounded window to finish cleanly before force-aborting remaining tasks.
                shadow_tasks.shutdown().await;
                if !bg_tasks.is_empty() {
                    let _ = tokio::time::timeout(std::time::Duration::from_millis(650), async {
                        while bg_tasks.join_next().await.is_some() {}
                    })
                    .await;
                }
                bg_tasks.shutdown().await;
                velda_sock::socket::global_socket_manager()
                    .release_shadow_udp(&format!("shadow_probe_worker_{worker_id}"));
            });
        })
        .expect("Failed to spawn shadow worker thread")
}

/// Helper registering declared plugin background workloads (`pbww() > 0`) into a task [`JoinSet`].
fn register_background_plugins(
    tasks: &mut JoinSet<()>,
    plugins: &[velda_plugin::LoadedPlugin],
    shutdown: watch::Receiver<bool>,
) {
    for plugin in plugins {
        let p = plugin.clone();
        let s = shutdown.clone();
        tasks.spawn(async move {
            let id = p.id().to_string();
            let pbww = p.pbww();
            let Some(fut) = p.run_background(s) else {
                tracing::warn!(
                    plugin_id = %id,
                    pbww,
                    "Plugin declared pbww > 0 but provided no background task"
                );
                return;
            };
            tracing::info!(
                plugin_id = %id,
                pbww,
                "Background workload starting on Shadow Worker"
            );
            if let Err(e) = fut.await {
                tracing::error!(plugin_id = %id, error = %e, "Background workload exited with error");
            } else {
                tracing::info!(plugin_id = %id, "Background workload stopped cleanly");
            }
        });
    }
}
