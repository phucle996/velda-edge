use std::sync::Arc;
use tokio::sync::watch;
use velda_core::hardware::{CorePartition, HardwareTopology, L3LanePlan, init_hardware_topology};
use velda_ingress::IngressEngine;

use crate::app::config::EdgeConfig;
use crate::app::profile::{RuntimeProfile, resolve_runtime_profile};
use crate::app::reload::load_initial_runtime;
use crate::error::EdgeError;
use crate::runtime::{SharedRuntime, new_shared_runtime};

pub struct EdgeSupervisor {
    pub config: EdgeConfig,
    pub hardware: HardwareTopology,
    pub runtime_profile: RuntimeProfile,
    pub core_partition: CorePartition,
    pub etp_lane_plan: L3LanePlan,
    pub shared_runtime: SharedRuntime,
    pub engine: IngressEngine,
    pub metrics: Arc<velda_observability::MetricsStore>,
}

impl EdgeSupervisor {
    #[inline]
    pub fn bootstrap(config: EdgeConfig) -> Result<Self, EdgeError> {
        bootstrap(config)
    }

    #[inline]
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) -> Result<(), EdgeError> {
        let worker_count = self.runtime_profile.transport.io_workers.max(1);
        let cpu_pinning = self.runtime_profile.transport.cpu_pinning;
        let gw = crate::app::gateway::start_gateway(
            self.engine,
            self.shared_runtime.clone(),
            worker_count,
            cpu_pinning,
            &self.core_partition,
            &self.etp_lane_plan,
            shutdown.clone(),
        )?;

        velda_plugin::register_traffic_runtime_handles(gw.traffic_handles.clone());

        let coordinator = Arc::new(tokio::sync::Mutex::new(
            velda_plugin::create_plugin_task_state(),
        ));
        {
            let rt = self.shared_runtime.load();
            let mut guard = coordinator.lock().await;
            velda_plugin::reconcile_plugin_tasks(
                &mut guard,
                &rt.plugins.arena,
                &rt.plugins.task_plan,
                &rt.plugins.background_fingerprints,
                &gw.supervisor,
                &gw.shadow,
            )
            .await;
        }

        let socket_path = self.config.socket_path.clone();
        let runtime_dir = self.config.runtime_dir();
        if let Err(e) = velda_sock::socket::global_socket_manager()
            .register_management_uds(socket_path.to_string_lossy().to_string(), "gateway_ipc")
        {
            tracing::warn!(error = %e, "Gateway IPC UDS socket claim collision");
        }

        let reload_target = crate::app::ipc::IpcReloadTarget {
            runtime_dir,
            shared_runtime: self.shared_runtime.clone(),
            engine_handle: Some(gw.engine_handle.clone()),
            supervisor: gw.supervisor.clone(),
            shadow: gw.shadow.clone(),
            coordinator: Some(Arc::clone(&coordinator)),
            reload_lock: Arc::new(tokio::sync::Mutex::new(())),
        };
        let ipc_shutdown = shutdown.clone();
        drop(velda_plugin::spawn_task(
            &gw.supervisor,
            velda_plugin::Task {
                name: "ipc_server",
                task_weight: 1,
                fut: async move {
                    if let Err(e) =
                        crate::app::ipc::run_ipc_server(socket_path, reload_target, ipc_shutdown)
                            .await
                    {
                        tracing::error!(error = %e, "IPC server task exited with error");
                    }
                },
            },
        ));

        let overload_tracker = self.shared_runtime.load().overload.clone();
        let overload_shutdown = shutdown.clone();
        drop(velda_plugin::spawn_task(
            &gw.supervisor,
            velda_plugin::Task {
                name: "overload_monitor",
                task_weight: 1,
                fut: crate::app::overload::run_overload_monitor(
                    overload_tracker,
                    crate::app::overload::DEFAULT_OVERLOAD_SAMPLE_INTERVAL,
                    overload_shutdown,
                ),
            },
        ));

        if !*shutdown.borrow() {
            loop {
                match shutdown.changed().await {
                    Ok(()) if *shutdown.borrow() => break,
                    Err(_) => break,
                    Ok(()) => {}
                }
            }
        }
        {
            let mut guard = coordinator.lock().await;
            velda_plugin::shutdown_plugin_tasks(&mut guard).await;
        }
        gw.shutdown_and_join().await
    }
}

pub fn bootstrap(config: EdgeConfig) -> Result<EdgeSupervisor, EdgeError> {
    let hardware = HardwareTopology::probe();
    let _ = init_hardware_topology(hardware);
    velda_core::clock::init_clock();

    let runtime_dir = config.runtime_dir();
    velda_plugin::custom::set_artifacts_dir(config.storage_dir.join("artifacts"));

    let runtime_profile = resolve_runtime_profile(&runtime_dir, &hardware);
    let worker_count = runtime_profile.transport.io_workers.max(1);
    let allowed_cores = velda_core::worker::get_allowed_cores();
    let core_partition = velda_core::hardware::CorePartition::plan(&allowed_cores);
    let worker_cores: Vec<usize> = (0..worker_count)
        .map(|w| core_partition.traffic_cores[w % core_partition.traffic_cores.len()])
        .collect();
    let etp_lane_plan = velda_core::hardware::plan_etp_l3_lanes(&worker_cores);
    velda_core::worker::set_l3_lane_count(etp_lane_plan.total_lanes);
    velda_etp::set_worker_lane_count(etp_lane_plan.total_lanes);

    let arena_budget = (runtime_profile.hardware.detected_ram_bytes / 2)
        .clamp(64 * 1024 * 1024, velda_core::memory::MAX_ARENA_BYTES);
    let arena = velda_core::memory::init_global_memory_arena(velda_core::memory::ArenaConfig {
        max_bytes: arena_budget,
        num_lanes: runtime_profile.hardware.worker_threads.max(1),
        ..Default::default()
    });
    arena.maintain_ready_reserve();

    let initial_runtime = load_initial_runtime(&runtime_dir, &runtime_profile)?;

    let initial_listeners = initial_runtime.config.listeners.len();
    let initial_routes = initial_runtime.config.routes.len();

    let shared_runtime = new_shared_runtime(initial_runtime);

    let mut engine = IngressEngine::new();
    let tcp_cfg = runtime_profile.to_tcp_listener_config();
    let udp_cfg = runtime_profile.to_udp_socket_config();
    let bindings = shared_runtime
        .load()
        .config
        .active_bindings_with_configs(Some(&tcp_cfg), Some(&udp_cfg))?;
    for binding in bindings {
        engine.add_binding(binding)?;
    }

    tracing::info!(
        listeners = initial_listeners,
        routes = initial_routes,
        storage = %config.storage_dir.display(),
        cores = hardware.available_cores,
        ram_bytes = hardware.memory.total_bytes,
        workers = runtime_profile.transport.io_workers,
        kernel_version = %hardware.kernel.version,
        rmem_max = ?hardware.kernel.rmem_max,
        wmem_max = ?hardware.kernel.wmem_max,
        "Velda Edge supervisor bootstrapped successfully"
    );

    let metrics = velda_observability::global_metrics();

    Ok(EdgeSupervisor {
        config,
        hardware,
        runtime_profile,
        core_partition,
        etp_lane_plan,
        shared_runtime,
        engine,
        metrics,
    })
}
