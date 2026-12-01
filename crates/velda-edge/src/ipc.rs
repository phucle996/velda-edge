//! Unix Domain Socket (UDS) IPC listener (`velda_edge::ipc`).
//!
//! ```text
//!   velda-sync ──(velda.sock JSON line)──► run_ipc_server() [task on SupervisorHandle]
//!                                            └─► dispatch Task("hot_reload") onto SupervisorHandle
//!                                                  └─► apply_reload() + reconcile_plugin_tasks()
//! ```
//!
//! Listens on a dedicated local socket (e.g. `velda.sock`) to receive
//! [`SyncNotification`] messages from `velda-sync`, offloading each reload cycle
//! as an independent task onto `SupervisorHandle` so accept latency stays non-blocking.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{Mutex, watch};

use velda_ingress::IngressHandle;
use velda_plugin::{PluginTaskState, Task, TaskHandle, reconcile_plugin_tasks, spawn_task};
use velda_sync::ipc::SyncNotification;

use crate::error::EdgeError;
use crate::reload::apply_reload;
use crate::runtime::SharedRuntime;

/// Runtime context passed into `hot_reload` tasks dispatched by [`run_ipc_server`].
#[derive(Clone)]
pub struct IpcReloadTarget {
    pub runtime_dir: PathBuf,
    pub shared_runtime: SharedRuntime,
    pub engine_handle: Option<IngressHandle>,
    pub supervisor: TaskHandle,
    pub shadow: Vec<TaskHandle>,
    pub coordinator: Option<Arc<Mutex<PluginTaskState>>>,
    pub reload_lock: Arc<Mutex<()>>,
}

/// Starts the Unix Domain Socket IPC server loop.
///
/// Runs continuously until `shutdown` is signaled. Dispatches incoming notifications as
/// concrete `hot_reload` tasks onto `target.supervisor` and unlinks stale socket files cleanly.
pub async fn run_ipc_server(
    socket_path: PathBuf,
    target: IpcReloadTarget,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), EdgeError> {
    if let Some(parent) = socket_path.parent() {
        fs::create_dir_all(parent)?;
    }

    if socket_path.exists() {
        let _ = fs::remove_file(&socket_path);
    }

    let listener = UnixListener::bind(&socket_path)?;
    tracing::info!(socket = %socket_path.display(), "IPC UDS server listening for sync notifications");

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    tracing::info!("IPC UDS server received shutdown signal; stopping accept loop");
                    break;
                }
            }
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _addr)) => {
                        let target_clone = target.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_ipc_client(stream, &target_clone).await {
                                tracing::error!(error = %e, "Failed to process IPC client connection");
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "IPC UDS accept error");
                    }
                }
            }
        }
    }

    if socket_path.exists() {
        let _ = fs::remove_file(&socket_path);
    }

    Ok(())
}

async fn handle_ipc_client(
    stream: tokio::net::UnixStream,
    target: &IpcReloadTarget,
) -> Result<(), EdgeError> {
    let reader = BufReader::new(stream);
    let mut lines = reader.lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        match serde_json::from_str::<SyncNotification>(trimmed) {
            Ok(notif) => {
                tracing::debug!(changed = ?notif.changed_domains, "Received IPC sync notification");
                let job = target.clone();
                let join = spawn_task(
                    &target.supervisor,
                    Task {
                        name: "hot_reload",
                        task_weight: 1,
                        fut: async move {
                            let _guard = job.reload_lock.lock().await;
                            match apply_reload(
                                &job.shared_runtime,
                                &job.runtime_dir,
                                &notif,
                                job.engine_handle.as_ref(),
                            )
                            .await
                            {
                                Ok(_) => {
                                    if let Some(ref coord) = job.coordinator {
                                        let plugins = job
                                            .shared_runtime
                                            .load()
                                            .plugins
                                            .background_plugins
                                            .clone();
                                        let mut guard = coord.lock().await;
                                        reconcile_plugin_tasks(
                                            &mut guard,
                                            &plugins,
                                            &job.supervisor,
                                            &job.shadow,
                                        )
                                        .await;
                                    }
                                }
                                Err(e) => {
                                    tracing::error!(error = %e, "Failed to apply runtime reload from IPC notification");
                                }
                            }
                        },
                    },
                );
                let _ = join.await;
            }
            Err(e) => {
                tracing::warn!(error = %e, raw = %trimmed, "Malformed IPC notification payload");
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Runtime, new_shared_runtime};
    use std::collections::HashMap;
    use std::time::Duration;
    use tempfile::tempdir;
    use velda_sync::ipc::send_notification;
    use velda_sync::post_sync::listener::{
        ListenerApplicationConfig, ListenerConfig, ListenerTransportConfig,
        compile_listeners_to_binary,
    };

    #[tokio::test]
    async fn test_ipc_server_receives_and_applies_reload() {
        let tmp = tempdir().unwrap();
        let socket_path = tmp.path().join("edge_test.sock");
        let runtime_dir = tmp.path().join("runtime");
        fs::create_dir_all(&runtime_dir).unwrap();

        let listeners = vec![ListenerConfig {
            id: "ipc-test".into(),
            address: "127.0.0.1:9099".into(),
            transport: ListenerTransportConfig {
                protocol: "tcp".into(),
            },
            application: ListenerApplicationConfig {
                protocol: "raw".into(),
                version: None,
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: Default::default(),
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            raw: None,
            telemetry_sampling: None,
        }];
        let bin = compile_listeners_to_binary(&listeners, 77, [0u8; 32]).unwrap();
        fs::write(runtime_dir.join("listeners.bin"), bin).unwrap();

        let shared = new_shared_runtime(Runtime::empty());
        assert_eq!(shared.load().revision, 0);

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let target = IpcReloadTarget {
            runtime_dir: runtime_dir.clone(),
            shared_runtime: shared.clone(),
            engine_handle: None,
            supervisor: velda_plugin::current_task_handle(),
            shadow: Vec::new(),
            coordinator: None,
            reload_lock: Arc::new(Mutex::new(())),
        };
        let s_path = socket_path.clone();
        let server_task =
            tokio::spawn(async move { run_ipc_server(s_path, target, shutdown_rx).await });

        tokio::time::sleep(Duration::from_millis(50)).await;

        let notif = SyncNotification {
            manifest_revision: Some(77),
            bin_path: "runtime/listeners.bin".into(),
            changed_domains: vec!["listeners".into()],
            domain_revisions: HashMap::new(),
            domain_bins: HashMap::new(),
        };

        send_notification(&socket_path, &notif).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert_eq!(shared.load().revision, 77);
        assert_eq!(shared.load().config.listeners.len(), 1);
        assert_eq!(shared.load().config.listeners[0].id, "ipc-test");

        shutdown_tx.send(true).unwrap();
        let _ = server_task.await;
        assert!(!socket_path.exists());
    }
}
