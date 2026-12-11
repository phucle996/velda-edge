use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};

pub const CORE_ROLE_INGRESS: u8 = 1 << 0;
pub const CORE_ROLE_COMPUTE: u8 = 1 << 1;
pub const CORE_ROLE_HYBRID: u8 = CORE_ROLE_INGRESS | CORE_ROLE_COMPUTE;

#[inline(always)]
pub const fn core_can_ingress(role: u8) -> bool {
    (role & CORE_ROLE_INGRESS) != 0
}

#[inline(always)]
pub const fn core_can_compute(role: u8) -> bool {
    (role & CORE_ROLE_COMPUTE) != 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerLaneContext {
    pub core_lane: usize,
    pub core_id: usize,
    pub l3_domain: usize,
    pub l3_lane: usize,
    pub is_l3_lane_leader: bool,
    pub core_role: u8,
}

static NEXT_AUTO_CORE_LANE: AtomicUsize = AtomicUsize::new(0);
static L3_LANE_COUNT: AtomicUsize = AtomicUsize::new(1);

#[inline]
pub fn set_l3_lane_count(count: usize) {
    L3_LANE_COUNT.store(count.max(1), Ordering::Release);
}

#[inline(always)]
pub fn l3_lane_count() -> usize {
    L3_LANE_COUNT.load(Ordering::Acquire)
}

thread_local! {
    static WORKER_LANE_CTX: Cell<Option<WorkerLaneContext>> = const { Cell::new(None) };
}

#[cold]
#[inline(never)]
fn init_auto_lane_context() -> WorkerLaneContext {
    let core_lane = NEXT_AUTO_CORE_LANE.fetch_add(1, Ordering::Relaxed);
    let ctx = WorkerLaneContext {
        core_lane,
        core_id: core_lane,
        l3_domain: 0,
        l3_lane: 0,
        is_l3_lane_leader: true,
        core_role: CORE_ROLE_HYBRID,
    };
    WORKER_LANE_CTX.with(|cell| cell.set(Some(ctx)));
    ctx
}

#[inline]
pub fn set_worker_lane_context(ctx: WorkerLaneContext) {
    WORKER_LANE_CTX.with(|cell| cell.set(Some(ctx)));
}

#[inline]
pub fn set_current_core_lane(core_lane: usize) {
    WORKER_LANE_CTX.with(|cell| {
        let mut ctx = cell.get().unwrap_or(WorkerLaneContext {
            core_lane,
            core_id: core_lane,
            l3_domain: 0,
            l3_lane: 0,
            is_l3_lane_leader: true,
            core_role: CORE_ROLE_HYBRID,
        });
        ctx.core_lane = core_lane;
        cell.set(Some(ctx));
    });
}

#[inline(always)]
pub fn current_lane_context() -> WorkerLaneContext {
    WORKER_LANE_CTX.with(|cell| cell.get().unwrap_or_else(init_auto_lane_context))
}

#[inline(always)]
pub fn current_core_lane() -> usize {
    current_lane_context().core_lane
}

#[inline(always)]
pub fn current_l3_lane() -> usize {
    current_lane_context().l3_lane
}

#[inline(always)]
pub fn current_core_role() -> u8 {
    current_lane_context().core_role
}

#[inline(always)]
pub fn current_core_can_ingress() -> bool {
    core_can_ingress(current_core_role())
}

#[inline(always)]
pub fn current_core_can_compute() -> bool {
    core_can_compute(current_core_role())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkerId(pub u32);

#[repr(C, align(64))]
#[derive(Debug)]
pub struct LaneTaskLoad {
    pub active_weight: AtomicU32,
    pub active_tasks: AtomicU32,
}

#[inline]
pub const fn create_lane_task_load() -> LaneTaskLoad {
    LaneTaskLoad {
        active_weight: AtomicU32::new(0),
        active_tasks: AtomicU32::new(0),
    }
}

#[inline(always)]
pub fn register_task_weight(load: &LaneTaskLoad, task_weight: u8) {
    load.active_tasks.fetch_add(1, Ordering::AcqRel);
    if task_weight > 0 {
        load.active_weight
            .fetch_add(task_weight as u32, Ordering::AcqRel);
    }
}

#[inline(always)]
pub fn try_register_task_weight(load: &LaneTaskLoad, max_tasks: u32, task_weight: u8) -> bool {
    let reserved = load
        .active_tasks
        .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
            (cur < max_tasks).then_some(cur + 1)
        });
    if reserved.is_err() {
        return false;
    }
    if task_weight > 0 {
        load.active_weight
            .fetch_add(task_weight as u32, Ordering::AcqRel);
    }
    true
}

#[inline(always)]
pub fn unregister_task_weight(load: &LaneTaskLoad, task_weight: u8) -> bool {
    if task_weight > 0 {
        load.active_weight
            .fetch_sub(task_weight as u32, Ordering::AcqRel);
    }
    load.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1
}

#[inline]
pub fn select_lightest_lane<T>(items: &[T], load_of: impl Fn(&T) -> &LaneTaskLoad) -> Option<&T> {
    items.iter().min_by_key(|item| {
        let l = load_of(item);
        (
            l.active_weight.load(Ordering::Acquire),
            l.active_tasks.load(Ordering::Acquire),
        )
    })
}

impl std::fmt::Display for WorkerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "worker-{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkerRole {
    Traffic,
    Shadow,
}

impl std::fmt::Display for WorkerRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Traffic => write!(f, "Traffic"),
            Self::Shadow => write!(f, "Shadow"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkerState {
    Starting,
    Running,
    Draining,
    Stopped,
    Panicked,
}

impl std::fmt::Display for WorkerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Starting => write!(f, "Starting"),
            Self::Running => write!(f, "Running"),
            Self::Draining => write!(f, "Draining"),
            Self::Stopped => write!(f, "Stopped"),
            Self::Panicked => write!(f, "Panicked"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerDescriptor {
    pub id: WorkerId,
    pub core_id: usize,
    pub role: WorkerRole,
    pub state: WorkerState,
    pub thread_name: String,
}

#[derive(Debug, Default)]
pub struct WorkerRegistry {
    workers: RwLock<Vec<WorkerDescriptor>>,
}

static GLOBAL_WORKER_REGISTRY: OnceLock<WorkerRegistry> = OnceLock::new();

pub fn global_worker_registry() -> &'static WorkerRegistry {
    GLOBAL_WORKER_REGISTRY.get_or_init(WorkerRegistry::new)
}

impl WorkerRegistry {
    pub fn new() -> Self {
        Self {
            workers: RwLock::new(Vec::new()),
        }
    }

    pub fn register(
        &self,
        id: WorkerId,
        core_id: usize,
        role: WorkerRole,
        thread_name: impl Into<String>,
    ) {
        let descriptor = WorkerDescriptor {
            id,
            core_id,
            role,
            state: WorkerState::Starting,
            thread_name: thread_name.into(),
        };

        let mut workers = self.workers.write().unwrap();
        if let Some(pos) = workers.iter().position(|w| w.id == id && w.role == role) {
            workers[pos] = descriptor;
        } else {
            workers.push(descriptor);
        }
    }

    pub fn set_state(&self, id: WorkerId, role: WorkerRole, state: WorkerState) {
        let Ok(mut workers) = self.workers.write() else {
            return;
        };
        if let Some(worker) = workers.iter_mut().find(|w| w.id == id && w.role == role) {
            worker.state = state;
        }
    }

    pub fn list(&self) -> Vec<WorkerDescriptor> {
        self.workers.read().unwrap().clone()
    }

    pub fn active_count(&self) -> usize {
        self.workers
            .read()
            .unwrap()
            .iter()
            .filter(|w| w.state == WorkerState::Running || w.state == WorkerState::Draining)
            .count()
    }

    pub fn clear(&self) {
        if let Ok(mut workers) = self.workers.write() {
            workers.clear();
        }
    }
}

pub fn get_allowed_cores() -> Vec<usize> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `cpu_set_t` is a POD C bitset; `sched_getaffinity` writes up to `size_of::<cpu_set_t>()` bytes.
        let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        let ret =
            unsafe { libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) };
        if ret == 0 {
            let mut cores = Vec::new();
            for i in 0..libc::CPU_SETSIZE as usize {
                // SAFETY: `i < CPU_SETSIZE` and `set` was initialized by `sched_getaffinity`.
                if unsafe { libc::CPU_ISSET(i, &set) } {
                    cores.push(i);
                }
            }
            if !cores.is_empty() {
                return cores;
            }
        }
    }

    let count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    (0..count).collect()
}

pub fn pin_current_thread_to_core(core_id: usize) -> bool {
    #[cfg(target_os = "linux")]
    {
        if core_id >= libc::CPU_SETSIZE as usize {
            return false;
        }
        // SAFETY: `cpu_set_t` is a POD C bitset and `core_id < CPU_SETSIZE`.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_SET(core_id, &mut set);
            libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) == 0
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = core_id;
        true
    }
}

#[repr(C, align(64))]
#[derive(Debug)]
struct WatchdogCacheLine {
    slots: [AtomicU64; 8],
}

impl WatchdogCacheLine {
    fn zeroed() -> Self {
        Self {
            slots: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

#[derive(Debug)]
pub struct WorkerHeartbeats {
    lines: Box<[WatchdogCacheLine]>,
    worker_count: usize,
}

impl WorkerHeartbeats {
    pub fn new(worker_count: usize) -> Self {
        let count = worker_count.max(1);
        let num_lines = count.div_ceil(8);
        let lines = (0..num_lines)
            .map(|_| WatchdogCacheLine::zeroed())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            lines,
            worker_count: count,
        }
    }

    #[inline(always)]
    pub const fn worker_count(&self) -> usize {
        self.worker_count
    }

    #[inline(always)]
    pub fn touch(&self, worker_id: usize, now_ns: u64) {
        if worker_id < self.worker_count {
            self.lines[worker_id >> 3].slots[worker_id & 7].store(now_ns, Ordering::Relaxed);
        }
    }

    pub fn stamp_all(&self, now_ns: u64) {
        for id in 0..self.worker_count {
            self.touch(id, now_ns);
        }
    }

    #[inline]
    pub fn all_alive(&self, now_ns: u64, max_stall_ns: u64) -> bool {
        for id in 0..self.worker_count {
            let last = self.lines[id >> 3].slots[id & 7].load(Ordering::Relaxed);
            if last == 0 || now_ns.saturating_sub(last) > max_stall_ns {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorePartition {
    pub allowed_cores: Vec<usize>,
    pub traffic_cores: Vec<usize>,
}

impl CorePartition {
    pub fn plan(allowed: &[usize]) -> Self {
        let cores = if allowed.is_empty() {
            vec![0]
        } else {
            allowed.to_vec()
        };

        Self {
            allowed_cores: cores.clone(),
            traffic_cores: cores,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_partition_plan() {
        let empty = CorePartition::plan(&[]);
        assert_eq!(empty.allowed_cores, vec![0]);
        assert_eq!(empty.traffic_cores, vec![0]);

        for cores in [
            vec![0],
            vec![0, 1],
            vec![0, 1, 2, 3],
            vec![10, 11, 12, 13, 14, 15, 16, 17],
        ] {
            let p = CorePartition::plan(&cores);
            assert_eq!(p.allowed_cores, cores);
            assert_eq!(p.traffic_cores, cores);
        }
    }

    #[test]
    fn worker_registry() {
        let reg = WorkerRegistry::new();
        let w_id = WorkerId(0);

        reg.register(w_id, 2, WorkerRole::Traffic, "velda-worker-0");
        reg.register(w_id, 2, WorkerRole::Shadow, "velda-shadow-0");
        assert_eq!(reg.list().len(), 2);

        reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Running);
        assert_eq!(reg.active_count(), 1);

        reg.set_state(w_id, WorkerRole::Shadow, WorkerState::Running);
        assert_eq!(reg.active_count(), 2);

        reg.set_state(w_id, WorkerRole::Traffic, WorkerState::Stopped);
        assert_eq!(reg.active_count(), 1);
    }

    #[test]
    fn allowed_cores_and_pin() {
        let cores = get_allowed_cores();
        assert!(!cores.is_empty());
        assert!(pin_current_thread_to_core(cores[0]));
    }

    #[test]
    fn worker_heartbeats() {
        assert_eq!(std::mem::align_of::<WatchdogCacheLine>(), 64);
        assert_eq!(std::mem::size_of::<WatchdogCacheLine>(), 64);

        let hb = WorkerHeartbeats::new(4);
        assert_eq!(hb.lines.len(), 1);
        assert_eq!(hb.worker_count(), 4);
        assert!(!hb.all_alive(1_000_000, 500_000));

        hb.stamp_all(1_000_000);
        assert!(hb.all_alive(1_400_000, 500_000));

        hb.touch(0, 2_000_000);
        hb.touch(1, 2_000_000);
        hb.touch(3, 2_000_000);
        assert!(!hb.all_alive(2_000_000, 500_000));

        hb.touch(2, 1_900_000);
        assert!(hb.all_alive(2_000_000, 500_000));
    }

    #[test]
    fn worker_lane_context() {
        let ctx = WorkerLaneContext {
            core_lane: 9,
            core_id: 17,
            l3_domain: 2,
            l3_lane: 3,
            is_l3_lane_leader: false,
            core_role: CORE_ROLE_INGRESS,
        };
        set_worker_lane_context(ctx);
        assert_eq!(current_lane_context(), ctx);
        assert_eq!(current_core_lane(), 9);
        assert_eq!(current_l3_lane(), 3);
        assert_eq!(current_core_role(), CORE_ROLE_INGRESS);
        assert!(current_core_can_ingress());
        assert!(!current_core_can_compute());

        set_current_core_lane(11);
        assert_eq!(current_core_lane(), 11);
        assert_eq!(current_l3_lane(), 3);
    }
}
