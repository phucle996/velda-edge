use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use velda_core::{
    LaneTaskLoad, create_lane_task_load, register_task_weight, select_lightest_lane,
    try_register_task_weight, unregister_task_weight,
};

use crate::background::BackgroundPlane;
use crate::error::PluginError;
use crate::plan::{MAX_GATEWAY_PLUGINS, MAX_PHASE_PLUGINS, PluginArena};

pub const MAX_TASK_WEIGHT: u8 = 100;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskKind {
    #[default]
    None = 0,
    Static = 1,
    Dynamic = 2,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskPlane {
    #[default]
    Frontline = 0,
    Shadow = 1,
    Supervisor = 2,
}

impl From<BackgroundPlane> for TaskPlane {
    #[inline(always)]
    fn from(p: BackgroundPlane) -> Self {
        match p {
            BackgroundPlane::Management => Self::Supervisor,
            BackgroundPlane::Shadow => Self::Shadow,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PluginTaskSpec {
    pub plugin_idx: u8,
    pub kind: TaskKind,
    pub plane: TaskPlane,
    pub weight: u8,
}

const _: () = assert!(std::mem::size_of::<PluginTaskSpec>() == 4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PluginTaskDescriptor {
    pub is_custom: bool,
    pub is_background_phase: bool,
    pub plane: TaskPlane,
    pub code_weight: u8,
    pub input_weight: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TaskPlan {
    pub specs: Vec<PluginTaskSpec>,
}

impl TaskPlan {
    #[inline]
    pub fn spec_for(&self, plugin_idx: u8) -> Option<PluginTaskSpec> {
        self.specs.get(plugin_idx as usize).copied()
    }
}

pub fn compute_plugin_task_spec(
    plugin_id: &str,
    plugin_idx: u8,
    desc: PluginTaskDescriptor,
) -> Result<PluginTaskSpec, PluginError> {
    if desc.is_custom {
        if desc.is_background_phase {
            let weight = desc
                .code_weight
                .checked_add(desc.input_weight)
                .ok_or_else(|| {
                    PluginError::Config(format!(
                        "Plugin '{plugin_id}' effective task_weight ({} + {}) overflowed u8",
                        desc.code_weight, desc.input_weight
                    ))
                })?;
            if weight == 0 {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}' attached to background phase requires effective task_weight > 0 (got 0 + {} + {})",
                    desc.code_weight, desc.input_weight
                )));
            }
            if weight > MAX_TASK_WEIGHT {
                return Err(PluginError::Config(format!(
                    "Plugin '{plugin_id}' effective task_weight ({weight} = 0 + {} + {}) exceeds max {MAX_TASK_WEIGHT}",
                    desc.code_weight, desc.input_weight
                )));
            }
            return Ok(PluginTaskSpec {
                plugin_idx,
                kind: TaskKind::Dynamic,
                plane: TaskPlane::Shadow,
                weight,
            });
        }

        if desc.code_weight > MAX_TASK_WEIGHT {
            return Err(PluginError::Config(format!(
                "Plugin '{plugin_id}' baseline code task_weight ({}) exceeds max {MAX_TASK_WEIGHT}",
                desc.code_weight
            )));
        }
        let plane = if desc.code_weight > 0 {
            TaskPlane::Shadow
        } else {
            TaskPlane::Frontline
        };
        return Ok(PluginTaskSpec {
            plugin_idx,
            kind: TaskKind::Dynamic,
            plane,
            weight: desc.code_weight,
        });
    }

    if desc.code_weight > MAX_TASK_WEIGHT {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' task_weight ({}) exceeds max {MAX_TASK_WEIGHT}",
            desc.code_weight
        )));
    }
    if desc.is_background_phase && desc.code_weight == 0 {
        return Err(PluginError::Config(format!(
            "Plugin '{plugin_id}' in background phase requires task_weight > 0"
        )));
    }
    if desc.code_weight == 0 {
        return Ok(PluginTaskSpec {
            plugin_idx,
            kind: TaskKind::None,
            plane: TaskPlane::Frontline,
            weight: 0,
        });
    }
    Ok(PluginTaskSpec {
        plugin_idx,
        kind: TaskKind::Static,
        plane: desc.plane,
        weight: desc.code_weight,
    })
}

pub fn plan_tasks_from_descriptors(
    items: &[(&str, PluginTaskDescriptor)],
) -> Result<(Vec<u8>, TaskPlan), PluginError> {
    if items.len() > MAX_GATEWAY_PLUGINS {
        return Err(PluginError::Config(format!(
            "Gateway declares {} plugins, exceeding hard u8 arena limit ({MAX_GATEWAY_PLUGINS})",
            items.len()
        )));
    }
    let mut background_indices = Vec::new();
    let mut specs = Vec::with_capacity(items.len());
    for (i, &(plugin_id, desc)) in items.iter().enumerate() {
        let idx = i as u8;
        if desc.is_background_phase {
            if background_indices.len() >= MAX_PHASE_PLUGINS {
                return Err(PluginError::Config(format!(
                    "Background phase exceeds max {MAX_PHASE_PLUGINS} plugins"
                )));
            }
            background_indices.push(idx);
        }
        specs.push(compute_plugin_task_spec(plugin_id, idx, desc)?);
    }
    Ok((background_indices, TaskPlan { specs }))
}

pub fn build_task_plan(
    arena: &PluginArena,
    background_indices: &[u8],
) -> Result<TaskPlan, PluginError> {
    if background_indices.len() > MAX_PHASE_PLUGINS {
        return Err(PluginError::Config(format!(
            "Background phase declares {} plugins, exceeding max {MAX_PHASE_PLUGINS}",
            background_indices.len()
        )));
    }
    let mut bg_bitmap = [false; MAX_GATEWAY_PLUGINS];
    for &idx in background_indices {
        if (idx as usize) >= arena.len() {
            return Err(PluginError::Config(format!(
                "Background phase index {idx} out of bounds for {} plugins",
                arena.len()
            )));
        }
        bg_bitmap[idx as usize] = true;
    }

    let mut specs = Vec::with_capacity(arena.len());
    for (i, plugin) in arena.plugins.iter().enumerate() {
        let idx = i as u8;
        let desc = PluginTaskDescriptor {
            is_custom: plugin.is_custom(),
            is_background_phase: bg_bitmap[i],
            plane: TaskPlane::from(plugin.background_plane()),
            code_weight: plugin.code_task_weight(),
            input_weight: plugin.input_task_weight(),
        };
        specs.push(compute_plugin_task_spec(plugin.id(), idx, desc)?);
    }

    Ok(TaskPlan { specs })
}

pub struct Task<F> {
    pub name: &'static str,
    pub task_weight: u8,
    pub fut: F,
}

impl<F> std::fmt::Debug for Task<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Task")
            .field("name", &self.name)
            .field("task_weight", &self.task_weight)
            .finish_non_exhaustive()
    }
}

struct TaskWeightGuard {
    task_weight: u8,
    load: Arc<LaneTaskLoad>,
    drained: Arc<Notify>,
}

impl Drop for TaskWeightGuard {
    #[inline]
    fn drop(&mut self) {
        if unregister_task_weight(&self.load, self.task_weight) {
            self.drained.notify_waiters();
        }
    }
}

struct GuardedFuture<F> {
    fut: F,
    _guard: TaskWeightGuard,
}

impl<F: Future<Output = ()>> Future for GuardedFuture<F> {
    type Output = ();

    #[inline(always)]
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        // SAFETY: `fut` is structurally pinned when `Self` is pinned; `_guard` is `Unpin`
        // and never exposed via `Pin`.
        let fut = unsafe { self.map_unchecked_mut(|s| &mut s.fut) };
        fut.poll(cx)
    }
}

#[derive(Clone, Debug)]
pub struct TaskHandle {
    pub rt_handle: tokio::runtime::Handle,
    pub load: Arc<LaneTaskLoad>,
    pub drained: Arc<Notify>,
    pub max_tasks: u32,
}

#[inline]
pub fn create_task_handle(rt_handle: tokio::runtime::Handle, max_tasks: u32) -> TaskHandle {
    TaskHandle {
        rt_handle,
        load: Arc::new(create_lane_task_load()),
        drained: Arc::new(Notify::new()),
        max_tasks,
    }
}

#[inline]
pub fn current_task_handle() -> TaskHandle {
    create_task_handle(tokio::runtime::Handle::current(), u32::MAX)
}

#[inline]
pub fn select_lightest_handle(handles: &[TaskHandle]) -> Option<&TaskHandle> {
    select_lightest_lane(handles, |h| &h.load)
}

#[inline(always)]
pub fn spawn_task<F>(handle: &TaskHandle, task: Task<F>) -> JoinHandle<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    register_task_weight(&handle.load, task.task_weight);
    let guard = TaskWeightGuard {
        task_weight: task.task_weight,
        load: Arc::clone(&handle.load),
        drained: Arc::clone(&handle.drained),
    };
    handle.rt_handle.spawn(GuardedFuture {
        fut: task.fut,
        _guard: guard,
    })
}

#[inline(always)]
pub fn try_spawn_task<F>(handle: &TaskHandle, task: Task<F>) -> Result<JoinHandle<()>, Task<F>>
where
    F: Future<Output = ()> + Send + 'static,
{
    if !try_register_task_weight(&handle.load, handle.max_tasks, task.task_weight) {
        return Err(task);
    }
    let guard = TaskWeightGuard {
        task_weight: task.task_weight,
        load: Arc::clone(&handle.load),
        drained: Arc::clone(&handle.drained),
    };
    Ok(handle.rt_handle.spawn(GuardedFuture {
        fut: task.fut,
        _guard: guard,
    }))
}

pub async fn wait_tasks_idle(handle: &TaskHandle) {
    use std::sync::atomic::Ordering;
    loop {
        let notified = handle.drained.notified();
        if handle.load.active_tasks.load(Ordering::Acquire) == 0 {
            return;
        }
        notified.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use tokio::sync::watch;

    #[tokio::test]
    async fn task_weight_and_drain() {
        let handle = create_task_handle(tokio::runtime::Handle::current(), 2);
        let (gate_tx, mut g1) = watch::channel(false);
        let mut g2 = gate_tx.subscribe();

        let j1 = try_spawn_task(
            &handle,
            Task {
                name: "w30",
                task_weight: 30,
                fut: async move {
                    let _ = g1.changed().await;
                },
            },
        )
        .unwrap();
        let j2 = try_spawn_task(
            &handle,
            Task {
                name: "w20",
                task_weight: 20,
                fut: async move {
                    let _ = g2.changed().await;
                },
            },
        )
        .unwrap();

        assert_eq!(handle.load.active_tasks.load(Ordering::Acquire), 2);
        assert_eq!(handle.load.active_weight.load(Ordering::Acquire), 50);

        assert!(
            try_spawn_task(
                &handle,
                Task {
                    name: "w10",
                    task_weight: 10,
                    fut: async {},
                },
            )
            .is_err()
        );

        let _ = gate_tx.send(true);
        let _ = (j1.await, j2.await);
        wait_tasks_idle(&handle).await;

        assert_eq!(handle.load.active_tasks.load(Ordering::Acquire), 0);
        assert_eq!(handle.load.active_weight.load(Ordering::Acquire), 0);
    }

    #[tokio::test]
    async fn select_lightest() {
        let rt = tokio::runtime::Handle::current();
        let h0 = create_task_handle(rt.clone(), 16);
        let h1 = create_task_handle(rt, 16);

        let (gate_tx, mut g) = watch::channel(false);
        let j = spawn_task(
            &h0,
            Task {
                name: "heavy",
                task_weight: 80,
                fut: async move {
                    let _ = g.changed().await;
                },
            },
        );

        let handles = [h0.clone(), h1.clone()];
        let picked = select_lightest_handle(&handles).unwrap();
        assert_eq!(picked.load.active_weight.load(Ordering::Acquire), 0);

        let _ = gate_tx.send(true);
        let _ = j.await;
        wait_tasks_idle(&h0).await;
        assert_eq!(h0.load.active_weight.load(Ordering::Acquire), 0);
    }
}
