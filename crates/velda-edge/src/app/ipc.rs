use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{Mutex, watch};

use velda_ingress::IngressHandle;
use velda_plugin::{PluginTaskState, Task, TaskHandle, reconcile_plugin_tasks, spawn_task};
use velda_sync::post_sync::ipc::SyncNotification;

use crate::app::reload::apply_reload;
use crate::error::EdgeError;
use crate::runtime::SharedRuntime;

#[derive(Clone)]
pub(crate) struct IpcReloadTarget {
    pub(crate) runtime_dir: PathBuf,
    pub(crate) shared_runtime: SharedRuntime,
    pub(crate) engine_handle: Option<IngressHandle>,
    pub(crate) supervisor: TaskHandle,
    pub(crate) shadow: Vec<TaskHandle>,
    pub(crate) coordinator: Option<Arc<Mutex<PluginTaskState>>>,
    pub(crate) reload_lock: Arc<Mutex<()>>,
}

pub(crate) async fn run_ipc_server(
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
        if let Some(parent) = socket_path.parent()
            && let Ok(meta) = fs::metadata(parent)
        {
            let _ = chown(&socket_path, Some(meta.uid()), Some(meta.gid()));
        }
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o660));
    }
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

        let notif = match serde_json::from_str::<SyncNotification>(trimmed) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(error = %e, raw = %trimmed, "Malformed IPC notification payload");
                continue;
            }
        };

        tracing::debug!(changed = ?notif.changed_domains, "Received IPC sync notification");
        let job = target.clone();
        let join = spawn_task(
            &target.supervisor,
            Task {
                name: "hot_reload",
                task_weight: 1,
                fut: async move {
                    let _guard = job.reload_lock.lock().await;
                    let _outcome = match apply_reload(
                        &job.shared_runtime,
                        &job.runtime_dir,
                        &notif,
                        job.engine_handle.as_ref(),
                    )
                    .await
                    {
                        Ok(o) => o,
                        Err(e) => {
                            tracing::error!(error = %e, "Failed to apply runtime reload from IPC notification");
                            return;
                        }
                    };
                    if let Some(ref coord) = job.coordinator {
                        let plugin_table = job.shared_runtime.load().plugins.clone();
                        let mut guard = coord.lock().await;
                        reconcile_plugin_tasks(
                            &mut guard,
                            &plugin_table.arena,
                            &plugin_table.task_plan,
                            &plugin_table.background_fingerprints,
                            &job.supervisor,
                            &job.shadow,
                        )
                        .await;
                    }
                },
            },
        );
        let _ = join.await;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Runtime, new_shared_runtime};
    use std::time::Duration;
    use tempfile::tempdir;
    use velda_sync::domain::listener::{
        ListenerApplicationConfig, ListenerConfig, compile_listeners_to_binary,
    };
    use velda_sync::post_sync::ipc::send_notification;

    #[tokio::test]
    async fn ipc_reload() {
        let tmp = tempdir().unwrap();
        let socket_path = tmp.path().join("edge_test.sock");
        let runtime_dir = tmp.path().join("runtime");
        fs::create_dir_all(&runtime_dir).unwrap();

        let listeners = vec![ListenerConfig {
            id: "ipc-test".into(),
            address: "127.0.0.1:9099".into(),
            application: ListenerApplicationConfig {
                protocol: "tcp".into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: Default::default(),
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            tcp: None,
            ai: None,
            telemetry_sampling: None,
            xdp: None,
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

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !socket_path.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(socket_path.exists(), "ipc socket did not bind in time");

        let notif = SyncNotification {
            manifest_revision: Some(77),
            changed_domains: vec!["listeners".into()],
        };

        send_notification(&socket_path, &notif).await.unwrap();
        let reload_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while shared.load().revision != 77 && tokio::time::Instant::now() < reload_deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        assert_eq!(shared.load().revision, 77);
        assert_eq!(shared.load().config.listeners.len(), 1);
        assert_eq!(shared.load().config.listeners[0].id, "ipc-test");

        shutdown_tx.send(true).unwrap();
        let _ = server_task.await;
        assert!(!socket_path.exists());
    }
}
