use std::time::Duration;
use tokio::sync::watch;

use crate::background::BackgroundPlane;
use crate::factory::LoadedPlugin;
use crate::task::{TaskHandle, select_lightest_handle};

pub struct RunningPluginTask {
    pub stop_tx: watch::Sender<bool>,
    pub join: tokio::task::JoinHandle<()>,
}

pub struct PluginTaskState {
    pub supervisor_fp: Vec<(String, u64)>,
    pub supervisor_tasks: Vec<RunningPluginTask>,
    pub shadow_tasks: Vec<RunningPluginTask>,
}

#[inline]
pub fn create_plugin_task_state() -> PluginTaskState {
    PluginTaskState {
        supervisor_fp: Vec::new(),
        supervisor_tasks: Vec::new(),
        shadow_tasks: Vec::new(),
    }
}

pub async fn reconcile_plugin_tasks(
    state: &mut PluginTaskState,
    plugins: &[LoadedPlugin],
    supervisor: &TaskHandle,
    shadow: &[TaskHandle],
) {
    let mut desired_mgmt: Vec<&LoadedPlugin> = Vec::new();
    let mut desired_shadow: Vec<&LoadedPlugin> = Vec::new();

    for plugin in plugins {
        if plugin.task_weight() == 0 {
            continue;
        }
        match plugin.background_plane() {
            BackgroundPlane::Management => desired_mgmt.push(plugin),
            BackgroundPlane::Shadow => desired_shadow.push(plugin),
        }
    }

    let next_mgmt_fp: Vec<(String, u64)> = desired_mgmt
        .iter()
        .map(|p| (p.id().to_string(), p.mgmt_config_fingerprint()))
        .collect();

    if next_mgmt_fp != state.supervisor_fp {
        stop_and_drain(&mut state.supervisor_tasks, Duration::from_secs(2)).await;
        for plugin in desired_mgmt {
            let (stop_tx, stop_rx) = watch::channel(false);
            if let Some(join) = plugin.clone().spawn_task(supervisor, stop_rx) {
                state
                    .supervisor_tasks
                    .push(RunningPluginTask { stop_tx, join });
            }
        }
        state.supervisor_fp = next_mgmt_fp;
    }

    stop_and_drain(&mut state.shadow_tasks, Duration::from_millis(650)).await;
    if shadow.is_empty() {
        return;
    }

    desired_shadow.sort_by_key(|p| std::cmp::Reverse(p.task_weight()));
    for plugin in desired_shadow {
        if let Some(target) = select_lightest_handle(shadow) {
            let (stop_tx, stop_rx) = watch::channel(false);
            if let Some(join) = plugin.clone().spawn_task(target, stop_rx) {
                state.shadow_tasks.push(RunningPluginTask { stop_tx, join });
            }
        }
    }
}

pub async fn shutdown_plugin_tasks(state: &mut PluginTaskState) {
    stop_and_drain(&mut state.shadow_tasks, Duration::from_millis(650)).await;
    stop_and_drain(&mut state.supervisor_tasks, Duration::from_secs(2)).await;
    state.supervisor_fp.clear();
}

async fn stop_and_drain(tasks: &mut Vec<RunningPluginTask>, timeout: Duration) {
    if tasks.is_empty() {
        return;
    }
    let drained = std::mem::take(tasks);
    for entry in &drained {
        let _ = entry.stop_tx.send(true);
    }
    let _ = tokio::time::timeout(timeout, async move {
        for entry in drained {
            let _ = entry.join.await;
        }
    })
    .await;
}
