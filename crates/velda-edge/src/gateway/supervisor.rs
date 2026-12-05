use tokio::sync::watch;
use velda_plugin::TaskHandle;

pub type SupervisorHandle = TaskHandle;

pub fn spawn_supervisor(
    mut shutdown: watch::Receiver<bool>,
) -> (SupervisorHandle, tokio::task::JoinHandle<()>) {
    let handle = velda_plugin::create_task_handle(tokio::runtime::Handle::current(), u32::MAX);
    velda_plugin::set_supervisor_handle(handle.clone());

    let drain_handle = handle.clone();
    let driver = tokio::spawn(async move {
        if !*shutdown.borrow() {
            loop {
                match shutdown.changed().await {
                    Ok(()) if *shutdown.borrow() => break,
                    Err(_) => break,
                    Ok(()) => {}
                }
            }
        }
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            velda_plugin::wait_tasks_idle(&drain_handle),
        )
        .await;
    });

    (handle, driver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use velda_plugin::Task;

    #[tokio::test]
    async fn test_supervisor_handle_executes_monomorphized_tasks_and_shuts_down() {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (sup_handle, sup_driver) = spawn_supervisor(shutdown_rx);

        let marker = Arc::new(AtomicBool::new(false));
        let marker_clone = Arc::clone(&marker);
        let t = velda_plugin::spawn_task(
            &sup_handle,
            Task {
                name: "unit_sup_task",
                task_weight: 5,
                fut: async move {
                    marker_clone.store(true, Ordering::Release);
                },
            },
        );
        let _ = t.await;

        let hook_marker = Arc::new(AtomicBool::new(false));
        let hook_clone = Arc::clone(&hook_marker);
        assert!(
            velda_plugin::try_dispatch_supervisor(Task {
                name: "unit_sup_hook",
                task_weight: 1,
                fut: async move {
                    hook_clone.store(true, Ordering::Release);
                },
            })
            .is_ok()
        );

        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(marker.load(Ordering::Acquire));
        assert!(hook_marker.load(Ordering::Acquire));
        assert_eq!(sup_handle.load.active_weight.load(Ordering::Acquire), 0);

        let _ = shutdown_tx.send(true);
        tokio::time::timeout(std::time::Duration::from_millis(200), sup_driver)
            .await
            .expect("supervisor must stop cleanly")
            .expect("supervisor task must not panic");
    }
}
