//! Process bootstrap and supervisor lifecycle owner.
//!
//! Executes cold-start initialization:
//! 1. Reads Last Known Good (LKG) binary artifacts from disk.
//! 2. Compiles initial in-memory [`Runtime`] snapshot into [`SharedRuntime`].
//! 3. Binds declarative ingress ports onto [`TrafficEngine`].
//! 4. Prepares [`EdgeSupervisor`] for execution.

use std::sync::Arc;
use tokio::sync::watch;
use velda_core::hardware::{HardwareTopology, init_hardware_topology};
use velda_ingress::IngressEngine;

use crate::config::EdgeConfig;
use crate::error::EdgeError;
use crate::profile::{RuntimeProfile, resolve_runtime_profile};
use crate::reload::load_initial_runtime;
use crate::runtime::{SharedRuntime, new_shared_runtime};

/// Composition root supervisor coordinating the lifecycle of `velda-edge`.
pub struct EdgeSupervisor {
    pub config: EdgeConfig,
    pub hardware: HardwareTopology,
    pub runtime_profile: RuntimeProfile,
    pub shared_runtime: SharedRuntime,
    pub engine: IngressEngine,
    pub metrics: Arc<velda_observability::MetricsStore>,
}

impl EdgeSupervisor {
    /// Cold-starts the supervisor from disk artifacts according to specified configuration.
    #[inline]
    pub fn bootstrap(config: EdgeConfig) -> Result<Self, EdgeError> {
        bootstrap(config)
    }

    /// Starts the gateway worker substrate, reconciles initial plugin tasks via `velda_plugin`,
    /// wires IPC and overload tasks onto Supervisor, and awaits clean shutdown.
    #[inline]
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) -> Result<(), EdgeError> {
        let worker_count = self.runtime_profile.transport.io_workers.max(1);
        let cpu_pinning = self.runtime_profile.transport.cpu_pinning;
        let gw = crate::gateway::start_gateway(
            self.engine,
            self.shared_runtime.clone(),
            worker_count,
            cpu_pinning,
            shutdown.clone(),
        )?;

        velda_plugin::register_traffic_runtime_handles(gw.traffic_handles.clone());

        let coordinator = Arc::new(tokio::sync::Mutex::new(
            velda_plugin::create_plugin_task_state(),
        ));
        {
            let plugins = self
                .shared_runtime
                .load()
                .plugins
                .background_plugins
                .clone();
            let mut guard = coordinator.lock().await;
            velda_plugin::reconcile_plugin_tasks(&mut guard, &plugins, &gw.supervisor, &gw.shadow)
                .await;
        }

        let socket_path = self.config.socket_path.clone();
        let runtime_dir = self.config.runtime_dir();
        if let Err(e) = velda_sock::socket::global_socket_manager()
            .register_management_uds(socket_path.to_string_lossy().to_string(), "gateway_ipc")
        {
            tracing::warn!(error = %e, "Gateway IPC UDS socket claim collision");
        }

        let reload_target = crate::ipc::IpcReloadTarget {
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
                        crate::ipc::run_ipc_server(socket_path, reload_target, ipc_shutdown).await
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
                fut: crate::overload::run_overload_monitor(
                    overload_tracker,
                    crate::overload::DEFAULT_OVERLOAD_SAMPLE_INTERVAL,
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

    /// Returns the hardware topology probed during cold-start bootstrap.
    #[inline]
    pub fn hardware(&self) -> HardwareTopology {
        self.hardware
    }

    /// Returns the active runtime tuning profile.
    #[inline]
    pub fn runtime_profile(&self) -> &RuntimeProfile {
        &self.runtime_profile
    }

    /// Returns a reference to the active shared runtime container.
    #[inline]
    pub fn shared_runtime(&self) -> &SharedRuntime {
        &self.shared_runtime
    }

    /// Returns a reference to the telemetry metrics store.
    #[inline]
    pub fn metrics(&self) -> &Arc<velda_observability::MetricsStore> {
        &self.metrics
    }
}

/// Cold-starts the supervisor from disk artifacts according to specified configuration.
pub fn bootstrap(config: EdgeConfig) -> Result<EdgeSupervisor, EdgeError> {
    // Probe host hardware topology once during cold-start bootstrap and cache in RAM
    let hardware = HardwareTopology::probe();
    let _ = init_hardware_topology(hardware);
    velda_core::clock::init_clock();

    let runtime_dir = config.runtime_dir();

    // Resolve runtime profile: file > probe fallback > write-back
    let runtime_profile = resolve_runtime_profile(&runtime_dir, &hardware);

    // Cold-start runtime snapshot assembly delegated entirely to reload subsystem
    let initial_runtime = load_initial_runtime(&runtime_dir, &runtime_profile)?;

    let initial_listeners = initial_runtime.config.listeners.len();
    let initial_routes = initial_runtime.config.routes.len();

    let shared_runtime = new_shared_runtime(initial_runtime);

    // Populate IngressEngine with declared ingress bindings tuned to runtime profile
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

    // Single process-wide metrics store. `global_metrics()` is get-or-init, so this returns the
    // same Arc that plugins instantiated during `load_initial_runtime` already captured.
    // Never construct a second `MetricsStore` here: it would diverge from the real global.
    let metrics = velda_observability::global_metrics();

    Ok(EdgeSupervisor {
        config,
        hardware,
        runtime_profile,
        shared_runtime,
        engine,
        metrics,
    })
}
