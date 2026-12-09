use std::time::Duration;
use tokio::sync::watch;

use crate::factory::LoadedPlugin;
use crate::plan::PluginArena;
use crate::task::{TaskHandle, TaskKind, TaskPlan, TaskPlane, select_lightest_handle};

pub struct RunningPluginTask {
    id: String,
    fingerprint: u64,
    stop_tx: watch::Sender<bool>,
    join: tokio::task::JoinHandle<()>,
}

pub struct PluginTaskState {
    supervisor_fp: Vec<(String, u64)>,
    supervisor_tasks: Vec<RunningPluginTask>,
    shadow_tasks: Vec<RunningPluginTask>,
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
    arena: &PluginArena,
    task_plan: &TaskPlan,
    fingerprints: &[(String, u64)],
    supervisor: &TaskHandle,
    shadow: &[TaskHandle],
) {
    let mut desired_mgmt: Vec<(&LoadedPlugin, u8)> = Vec::new();
    let mut desired_shadow: Vec<(&LoadedPlugin, u64, u8)> = Vec::new();

    for spec in &task_plan.specs {
        if spec.weight == 0 || spec.kind == TaskKind::None {
            continue;
        }
        let Some(plugin) = arena.get(spec.plugin_idx) else {
            continue;
        };
        match spec.plane {
            TaskPlane::Supervisor => desired_mgmt.push((plugin, spec.weight)),
            TaskPlane::Shadow => {
                let fp = fingerprints
                    .iter()
                    .find(|(id, _)| id == plugin.id())
                    .map(|(_, fp)| *fp)
                    .unwrap_or(0);
                desired_shadow.push((plugin, fp, spec.weight));
            }
            TaskPlane::Frontline => {}
        }
    }

    let next_mgmt_fp: Vec<(String, u64)> = desired_mgmt
        .iter()
        .map(|(p, _)| (p.id().to_string(), p.mgmt_config_fingerprint()))
        .collect();

    if next_mgmt_fp != state.supervisor_fp {
        stop_and_drain(&mut state.supervisor_tasks, Duration::from_secs(2)).await;
        for (plugin, weight) in desired_mgmt {
            let (stop_tx, stop_rx) = watch::channel(false);
            if let Some(join) = plugin
                .clone()
                .spawn_task_with_weight(supervisor, stop_rx, weight)
            {
                state.supervisor_tasks.push(RunningPluginTask {
                    id: plugin.id().to_string(),
                    fingerprint: plugin.mgmt_config_fingerprint(),
                    stop_tx,
                    join,
                });
            }
        }
        state.supervisor_fp = next_mgmt_fp;
    }

    if shadow.is_empty() {
        stop_and_drain(&mut state.shadow_tasks, Duration::from_millis(650)).await;
        return;
    }

    let mut kept: Vec<RunningPluginTask> = Vec::with_capacity(state.shadow_tasks.len());
    let mut to_stop: Vec<RunningPluginTask> = Vec::new();
    for task in std::mem::take(&mut state.shadow_tasks) {
        let unchanged = desired_shadow
            .iter()
            .any(|(p, fp, _)| p.id() == task.id && *fp == task.fingerprint);
        if unchanged {
            kept.push(task);
        } else {
            to_stop.push(task);
        }
    }
    state.shadow_tasks = kept;

    if !to_stop.is_empty() {
        stop_and_drain(&mut to_stop, Duration::from_millis(650)).await;
    }

    let mut to_spawn: Vec<(&LoadedPlugin, u64, u8)> = desired_shadow
        .into_iter()
        .filter(|(p, fp, _)| {
            !state
                .shadow_tasks
                .iter()
                .any(|t| t.id == p.id() && t.fingerprint == *fp)
        })
        .collect();

    to_spawn.sort_by_key(|(_, _, w)| std::cmp::Reverse(*w));
    for (plugin, fp, weight) in to_spawn {
        let Some(target) = select_lightest_handle(shadow) else {
            continue;
        };
        let (stop_tx, stop_rx) = watch::channel(false);
        if let Some(join) = plugin
            .clone()
            .spawn_task_with_weight(target, stop_rx, weight)
        {
            state.shadow_tasks.push(RunningPluginTask {
                id: plugin.id().to_string(),
                fingerprint: fp,
                stop_tx,
                join,
            });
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
