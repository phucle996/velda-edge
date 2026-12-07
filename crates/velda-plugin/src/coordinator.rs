use std::time::Duration;
use tokio::sync::watch;

use crate::background::BackgroundPlane;
use crate::factory::LoadedPlugin;
use crate::task::{TaskHandle, select_lightest_handle};

pub struct RunningPluginTask {
    stop_tx: watch::Sender<bool>,
    join: tokio::task::JoinHandle<()>,
}

pub struct PluginTaskState {
    supervisor_fp: Vec<(String, u64)>,
    shadow_fp: Vec<(String, u64)>,
    supervisor_tasks: Vec<RunningPluginTask>,
    shadow_tasks: Vec<RunningPluginTask>,
}

#[inline]
pub fn create_plugin_task_state() -> PluginTaskState {
    PluginTaskState {
        supervisor_fp: Vec::new(),
        shadow_fp: Vec::new(),
        supervisor_tasks: Vec::new(),
        shadow_tasks: Vec::new(),
    }
}

pub async fn reconcile_plugin_tasks(
    state: &mut PluginTaskState,
    plugins: &[LoadedPlugin],
    fingerprints: &[(String, u64)],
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

    let next_shadow_fp: Vec<(String, u64)> = desired_shadow
        .iter()
        .map(|p| {
            let fp = fingerprints
                .iter()
                .find(|(id, _)| id == p.id())
                .map(|(_, fp)| *fp)
                .unwrap_or(0);
            (p.id().to_string(), fp)
        })
        .collect();

    if next_shadow_fp == state.shadow_fp {
        return;
    }

    stop_and_drain(&mut state.shadow_tasks, Duration::from_millis(650)).await;
    if shadow.is_empty() {
        state.shadow_fp.clear();
        return;
    }

    desired_shadow.sort_by_key(|p| std::cmp::Reverse(p.task_weight()));
    for plugin in desired_shadow {
        let Some(target) = select_lightest_handle(shadow) else {
            continue;
        };
        let (stop_tx, stop_rx) = watch::channel(false);
        if let Some(join) = plugin.clone().spawn_task(target, stop_rx) {
            state.shadow_tasks.push(RunningPluginTask { stop_tx, join });
        }
    }
    state.shadow_fp = next_shadow_fp;
}

pub async fn shutdown_plugin_tasks(state: &mut PluginTaskState) {
    stop_and_drain(&mut state.shadow_tasks, Duration::from_millis(650)).await;
    stop_and_drain(&mut state.supervisor_tasks, Duration::from_secs(2)).await;
    state.supervisor_fp.clear();
    state.shadow_fp.clear();
}

async fn stop_and_drain(tasks: &mut Vec<RunningPluginTask>, timeout: Duration) {
    if tasks.is_empty() {
        return;
    }
    let drained = std::mem::take(tasks);
    let abort_handles: Vec<tokio::task::AbortHandle> =
        drained.iter().map(|e| e.join.abort_handle()).collect();
    for entry in &drained {
        let _ = entry.stop_tx.send(true);
    }
    let drained_ok = tokio::time::timeout(timeout, async move {
        let mut set = tokio::task::JoinSet::new();
        for entry in drained {
            set.spawn(async move {
                let _ = entry.join.await;
            });
        }
        while set.join_next().await.is_some() {}
    })
    .await
    .is_ok();
    if !drained_ok {
        for ah in abort_handles {
            ah.abort();
        }
    }
}
