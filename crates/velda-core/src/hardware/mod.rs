pub mod cpu;
pub mod kernel;
pub mod memory;
pub mod nic;
pub mod overload;
pub mod rdma;

use std::sync::OnceLock;

pub use crate::worker::CorePartition;
pub use cpu::{
    COMPUTE_CORES_DIVISOR, COMPUTE_SPLIT_MIN_CORES_PER_L3, CpuProfile, ETP_CORES_PER_LANE,
    L3LanePlan, copy_bulk_payload, plan_etp_l3_lanes, plan_l3_lanes, plan_l3_lanes_with_domains,
    prefetch_l1_line, prefetch_l2_range, prefetch_l3_range, probe_cpu, probe_cpu_l3_domain,
};
pub use kernel::{KernelProfile, KernelVersion, probe_kernel};
pub use memory::{MemoryProfile, probe_memory};
pub use nic::{IngressHashAuthority, NicProfile, ingress_steering_cpu, probe_nic};
pub use overload::{OverloadConfig, OverloadLevel, OverloadTracker, probe_memory_usage};
pub use rdma::{RdmaProfile, RdmaTransportType, RdmaVendor, probe_rdma};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareTopology {
    pub cpu: CpuProfile,
    pub memory: MemoryProfile,
    pub kernel: KernelProfile,
    pub nic: NicProfile,
    pub rdma: RdmaProfile,
    pub available_cores: usize,
    pub worker_threads: usize,
    pub memory_bytes: usize,
    pub optimal_max_idle_per_key: usize,
    pub concurrency_shards: usize,
}

#[inline]
pub const fn compute_optimal_pool_concurrency(
    worker_threads: usize,
    memory_bytes: usize,
) -> (usize, usize) {
    let workers = if worker_threads == 0 {
        1
    } else {
        worker_threads
    };
    let shards = {
        let val = (workers * 2).next_power_of_two();
        if val < 8 {
            8
        } else if val > 1024 {
            1024
        } else {
            val
        }
    };

    let target_total = {
        let val = workers * 256;
        if val < 1024 {
            1024
        } else if val > 65536 {
            65536
        } else {
            val
        }
    };

    let ram_safe_cap = if memory_bytes == 0 {
        1024
    } else {
        let cap = memory_bytes / 262_144;
        if cap < 128 { 128 } else { cap }
    };

    let total_pool = if target_total < ram_safe_cap {
        target_total
    } else {
        ram_safe_cap
    };

    let per_shard = (total_pool / shards) * 2;
    let max_idle = if per_shard < 128 {
        128
    } else if per_shard > 4096 {
        4096
    } else {
        per_shard
    };

    (max_idle, shards)
}

impl HardwareTopology {
    pub fn probe() -> Self {
        let cpu = probe_cpu();
        let memory = probe_memory();
        let kernel = probe_kernel();
        let nic = probe_nic();
        let rdma = rdma::probe_rdma();
        let (optimal_max_idle_per_key, concurrency_shards) =
            compute_optimal_pool_concurrency(cpu.available_cores, memory.total_bytes);

        Self {
            cpu,
            memory,
            kernel,
            nic,
            rdma,
            available_cores: cpu.available_cores,
            worker_threads: cpu.available_cores,
            memory_bytes: memory.total_bytes,
            optimal_max_idle_per_key,
            concurrency_shards,
        }
    }

    #[inline]
    pub fn new(cpu: CpuProfile, memory: MemoryProfile) -> Self {
        let kernel = probe_kernel();
        let (optimal_max_idle_per_key, concurrency_shards) =
            compute_optimal_pool_concurrency(cpu.available_cores, memory.total_bytes);
        Self {
            cpu,
            memory,
            kernel,
            nic: NicProfile::software("explicit topology: RSS not probed"),
            rdma: RdmaProfile::none("explicit topology: RDMA not probed"),
            available_cores: cpu.available_cores,
            worker_threads: cpu.available_cores,
            memory_bytes: memory.total_bytes,
            optimal_max_idle_per_key,
            concurrency_shards,
        }
    }

    #[inline]
    pub fn with_kernel(mut self, kernel: KernelProfile) -> Self {
        self.kernel = kernel;
        self
    }

    #[inline]
    pub fn with_nic(mut self, nic: NicProfile) -> Self {
        self.nic = nic;
        self
    }

    #[inline]
    pub fn with_rdma(mut self, rdma: RdmaProfile) -> Self {
        self.rdma = rdma;
        self
    }

    #[inline]
    pub fn with_workers(worker_threads: usize) -> Self {
        let cpu = CpuProfile::new(worker_threads, "explicit");
        let memory = MemoryProfile::new(1024 * 1024 * 1024, "default");
        Self::new(cpu, memory)
    }

    #[inline]
    pub fn with_workers_and_memory(worker_threads: usize, memory_bytes: usize) -> Self {
        let cpu = CpuProfile::new(worker_threads, "explicit");
        let memory = MemoryProfile::new(memory_bytes, "explicit");
        Self::new(cpu, memory)
    }

    #[inline]
    pub fn worker_threads(&self) -> usize {
        self.worker_threads
    }

    #[inline]
    pub fn available_cores(&self) -> usize {
        self.available_cores
    }

    #[inline]
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    #[inline]
    pub fn optimal_max_idle_per_key(&self) -> usize {
        self.optimal_max_idle_per_key
    }

    #[inline]
    pub fn concurrency_shards(&self) -> usize {
        self.concurrency_shards
    }
}

static TOPOLOGY: OnceLock<HardwareTopology> = OnceLock::new();

pub fn global_hardware_topology() -> &'static HardwareTopology {
    TOPOLOGY.get_or_init(HardwareTopology::probe)
}

#[inline]
pub fn optimal_max_idle_per_key() -> usize {
    global_hardware_topology().optimal_max_idle_per_key
}

#[inline]
pub fn concurrency_shards() -> usize {
    global_hardware_topology().concurrency_shards
}

#[allow(clippy::result_large_err)]
pub fn init_hardware_topology(topology: HardwareTopology) -> Result<(), HardwareTopology> {
    TOPOLOGY.set(topology)
}

pub fn set_current_thread_idle_priority() -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `sched_param` is a valid C POD struct; pid `0` targets the calling thread.
        unsafe {
            let param = libc::sched_param { sched_priority: 0 };
            if libc::sched_setscheduler(0, libc::SCHED_IDLE, &param) == 0 {
                return true;
            }
            libc::nice(19);
            true
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_topology() {
        let topo = HardwareTopology::probe();
        assert!(topo.available_cores >= 1);
        assert!(topo.worker_threads >= 1);
        assert!(topo.memory_bytes >= 1024 * 1024);
        assert!(topo.concurrency_shards >= 8);
        assert!(topo.optimal_max_idle_per_key >= 128);
        assert!(!topo.rdma.display_summary().is_empty());
    }

    #[test]
    fn topology_sizing() {
        let w8 = HardwareTopology::with_workers(8);
        assert_eq!(w8.worker_threads, 8);
        assert_eq!(w8.available_cores, 8);
        assert_eq!(w8.concurrency_shards, 16);

        let compute = HardwareTopology::with_workers_and_memory(16, 256 * 1024 * 1024);
        assert_eq!(compute.available_cores, 16);
        assert_eq!(compute.memory_bytes, 256 * 1024 * 1024);
        assert_eq!(compute.concurrency_shards, 32);

        let memory = HardwareTopology::with_workers_and_memory(2, 256 * 1024 * 1024 * 1024);
        assert_eq!(memory.available_cores, 2);
        assert_eq!(memory.memory_bytes, 256 * 1024 * 1024 * 1024);
        assert_eq!(memory.concurrency_shards, 8);
    }
}
