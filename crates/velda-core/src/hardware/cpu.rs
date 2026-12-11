#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuProfile {
    pub available_cores: usize,
    pub source: &'static str,
}

impl CpuProfile {
    #[inline]
    pub fn new(available_cores: usize, source: &'static str) -> Self {
        Self {
            available_cores: available_cores.max(1),
            source,
        }
    }
}

pub type CopyBulkFn = fn(src: &[u8], dst: &mut [u8]);

pub static COPY_BULK_FN: std::sync::LazyLock<CopyBulkFn> =
    std::sync::LazyLock::new(|| copy_bulk_payload);

#[inline]
pub fn copy_bulk_payload(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    dst[..len].copy_from_slice(&src[..len]);
}

pub fn probe_cpu() -> CpuProfile {
    if let Ok(content) = std::fs::read_to_string("/sys/fs/cgroup/cpu.max") {
        let mut parts = content.split_whitespace();
        if let (Some(quota_str), Some(period_str)) = (parts.next(), parts.next())
            && quota_str != "max"
            && let (Ok(quota), Ok(period)) =
                (quota_str.parse::<usize>(), period_str.parse::<usize>())
            && period > 0
        {
            return CpuProfile::new((quota / period).max(1), "cgroup_v2");
        }
    }

    if let (Ok(quota_content), Ok(period_content)) = (
        std::fs::read_to_string("/sys/fs/cgroup/cpu/cpu.cfs_quota_us"),
        std::fs::read_to_string("/sys/fs/cgroup/cpu/cpu.cfs_period_us"),
    ) && let (Ok(quota), Ok(period)) = (
        quota_content.trim().parse::<i64>(),
        period_content.trim().parse::<i64>(),
    ) && quota > 0
        && period > 0
    {
        return CpuProfile::new((quota as usize / period as usize).max(1), "cgroup_v1");
    }

    let host_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    CpuProfile::new(host_cores, "host_sysinfo")
}

#[inline(always)]
pub fn prefetch_l1_line(ptr: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: x86 prefetch is an architectural hint that never faults or dereferences memory.
    unsafe {
        core::arch::x86_64::_mm_prefetch(ptr as *const i8, core::arch::x86_64::_MM_HINT_T0);
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: AArch64 prfm is an architectural hint that never faults or writes memory.
    unsafe {
        core::arch::asm!(
            "prfm pldl1keep, [{0}]",
            in(reg) ptr,
            options(nostack, preserves_flags, readonly)
        );
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = ptr;
    }
}

#[inline(always)]
pub fn prefetch_l2_range(ptr: *const u8, size: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: x86 prefetch is a non-faulting architectural cache hint.
            unsafe {
                core::arch::x86_64::_mm_prefetch(
                    ptr.wrapping_add(offset) as *const i8,
                    core::arch::x86_64::_MM_HINT_T1,
                );
            }
            offset += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: AArch64 prfm is a non-faulting architectural cache hint.
            unsafe {
                let target = ptr.wrapping_add(offset);
                core::arch::asm!(
                    "prfm pldl2keep, [{0}]",
                    in(reg) target,
                    options(nostack, preserves_flags, readonly)
                );
            }
            offset += 64;
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (ptr, size);
    }
}

#[inline(always)]
pub fn prefetch_l3_range(ptr: *const u8, size: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: x86 prefetch is a non-faulting architectural cache hint.
            unsafe {
                core::arch::x86_64::_mm_prefetch(
                    ptr.wrapping_add(offset) as *const i8,
                    core::arch::x86_64::_MM_HINT_T2,
                );
            }
            offset += 64;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let mut offset = 0usize;
        while offset < size {
            // SAFETY: AArch64 prfm is a non-faulting architectural cache hint.
            unsafe {
                let target = ptr.wrapping_add(offset);
                core::arch::asm!(
                    "prfm pldl3keep, [{0}]",
                    in(reg) target,
                    options(nostack, preserves_flags, readonly)
                );
            }
            offset += 64;
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (ptr, size);
    }
}

pub const ETP_CORES_PER_LANE: usize = 8;
pub const COMPUTE_SPLIT_MIN_CORES_PER_L3: usize = 6;
pub const COMPUTE_CORES_DIVISOR: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct L3LanePlan {
    pub l3_domains: usize,
    pub total_lanes: usize,
    pub worker_l3_domain: Box<[usize]>,
    pub worker_lane: Box<[usize]>,
    pub worker_is_lane_leader: Box<[bool]>,
    pub worker_role: Box<[u8]>,
    pub compute_core_count: usize,
}

fn first_cpu_in_list(list: &str) -> Option<usize> {
    let first = list.trim().split(',').next()?.trim();
    let start = first.split('-').next()?.trim();
    start.parse::<usize>().ok()
}

pub fn probe_cpu_l3_domain(core_id: usize) -> usize {
    let cache_dir = format!("/sys/devices/system/cpu/cpu{core_id}/cache");
    let Ok(entries) = std::fs::read_dir(&cache_dir) else {
        return 0;
    };
    let mut best_level: u8 = 0;
    let mut best_domain: Option<usize> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(level_str) = std::fs::read_to_string(path.join("level")) else {
            continue;
        };
        let Ok(level) = level_str.trim().parse::<u8>() else {
            continue;
        };
        if level < best_level {
            continue;
        }
        let Ok(shared) = std::fs::read_to_string(path.join("shared_cpu_list")) else {
            continue;
        };
        if let Some(domain_id) = first_cpu_in_list(&shared) {
            best_level = level;
            best_domain = Some(domain_id);
        }
    }
    best_domain.unwrap_or(0)
}

pub fn plan_l3_lanes_with_domains(
    worker_cores: &[usize],
    enable_compute_split: bool,
    mut domain_of: impl FnMut(usize) -> usize,
) -> L3LanePlan {
    use crate::worker::{CORE_ROLE_COMPUTE, CORE_ROLE_HYBRID, CORE_ROLE_INGRESS};

    if worker_cores.is_empty() {
        return L3LanePlan {
            l3_domains: 1,
            total_lanes: 1,
            worker_l3_domain: Box::new([]),
            worker_lane: Box::new([]),
            worker_is_lane_leader: Box::new([]),
            worker_role: Box::new([]),
            compute_core_count: 0,
        };
    }

    let mut worker_l3_domain = vec![0usize; worker_cores.len()];
    let mut domains: Vec<(usize, Vec<usize>)> = Vec::new();
    for (wid, &core_id) in worker_cores.iter().enumerate() {
        let dom = domain_of(core_id);
        worker_l3_domain[wid] = dom;
        if let Some((_, members)) = domains.iter_mut().find(|(d, _)| *d == dom) {
            members.push(wid);
        } else {
            domains.push((dom, vec![wid]));
        }
    }
    domains.sort_unstable_by_key(|(d, _)| *d);

    let mut worker_lane = vec![0usize; worker_cores.len()];
    let mut worker_is_lane_leader = vec![false; worker_cores.len()];
    let mut worker_role = vec![CORE_ROLE_HYBRID; worker_cores.len()];
    let mut compute_core_count = 0usize;
    let mut lane_offset = 0usize;

    for (_, members) in &domains {
        let count = members.len();
        let k_d = count.div_ceil(ETP_CORES_PER_LANE).max(1);
        let split = enable_compute_split && count >= COMPUTE_SPLIT_MIN_CORES_PER_L3;
        let compute_n = if split {
            (count / COMPUTE_CORES_DIVISOR).max(1)
        } else {
            0
        };
        let ingress_n = count - compute_n;
        compute_core_count += compute_n;

        for (rank, &wid) in members.iter().enumerate() {
            worker_lane[wid] = lane_offset + (rank >> 3);
            worker_is_lane_leader[wid] = (rank & 7) == 0;
            worker_role[wid] = if !split {
                CORE_ROLE_HYBRID
            } else if rank < ingress_n {
                CORE_ROLE_INGRESS
            } else {
                CORE_ROLE_COMPUTE
            };
        }
        lane_offset += k_d;
    }

    L3LanePlan {
        l3_domains: domains.len().max(1),
        total_lanes: lane_offset.max(1),
        worker_l3_domain: worker_l3_domain.into_boxed_slice(),
        worker_lane: worker_lane.into_boxed_slice(),
        worker_is_lane_leader: worker_is_lane_leader.into_boxed_slice(),
        worker_role: worker_role.into_boxed_slice(),
        compute_core_count,
    }
}

pub fn plan_l3_lanes(worker_cores: &[usize], enable_compute_split: bool) -> L3LanePlan {
    plan_l3_lanes_with_domains(worker_cores, enable_compute_split, probe_cpu_l3_domain)
}

pub fn plan_etp_l3_lanes(worker_cores: &[usize]) -> L3LanePlan {
    plan_l3_lanes(worker_cores, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_cpu_valid() {
        let cpu = probe_cpu();
        assert!(cpu.available_cores >= 1);
        assert!(!cpu.source.is_empty());
    }

    #[test]
    fn copy_bulk_boundaries() {
        for size in [
            0, 1, 3, 4, 7, 8, 15, 16, 31, 32, 63, 64, 127, 128, 1024, 65536,
        ] {
            let src: Vec<u8> = (0..size).map(|i| (i % 255) as u8).collect();

            let mut dst_fn = vec![0u8; size];
            copy_bulk_payload(&src, &mut dst_fn);
            assert_eq!(src, dst_fn);

            let mut dst_static = vec![0u8; size];
            (*COPY_BULK_FN)(&src, &mut dst_static);
            assert_eq!(src, dst_static);
        }
    }

    #[test]
    fn l3_linear_lane_plan() {
        use crate::worker::{CORE_ROLE_COMPUTE, CORE_ROLE_HYBRID, CORE_ROLE_INGRESS};

        let cores_4: Vec<usize> = (0..4).collect();
        let p4 = plan_l3_lanes_with_domains(&cores_4, true, |_| 0);
        assert_eq!(p4.compute_core_count, 0);
        assert!(p4.worker_role.iter().all(|&r| r == CORE_ROLE_HYBRID));

        let cores_8: Vec<usize> = (0..8).collect();
        let p8 = plan_l3_lanes_with_domains(&cores_8, false, |_| 0);
        assert_eq!((p8.l3_domains, p8.total_lanes), (1, 1));
        assert_eq!(p8.worker_is_lane_leader.iter().filter(|&&b| b).count(), 1);
        assert_eq!(p8.compute_core_count, 0);
        assert!(p8.worker_role.iter().all(|&r| r == CORE_ROLE_HYBRID));

        let p8_split = plan_l3_lanes_with_domains(&cores_8, true, |_| 0);
        assert_eq!(p8_split.compute_core_count, 2);
        assert!(
            p8_split.worker_role[0..6]
                .iter()
                .all(|&r| r == CORE_ROLE_INGRESS)
        );
        assert!(
            p8_split.worker_role[6..8]
                .iter()
                .all(|&r| r == CORE_ROLE_COMPUTE)
        );

        let cores_12: Vec<usize> = (0..12).collect();
        let p12 = plan_l3_lanes_with_domains(&cores_12, true, |c| c / 6);
        assert_eq!((p12.l3_domains, p12.total_lanes), (2, 2));
        assert!(p12.worker_lane[0..6].iter().all(|&l| l == 0));
        assert!(p12.worker_lane[6..12].iter().all(|&l| l == 1));
        assert_eq!(p12.worker_is_lane_leader.iter().filter(|&&b| b).count(), 2);
        assert_eq!(p12.compute_core_count, 2);
        assert_eq!(p12.worker_role[5], CORE_ROLE_COMPUTE);
        assert_eq!(p12.worker_role[11], CORE_ROLE_COMPUTE);

        let cores_128: Vec<usize> = (0..128).collect();
        let xeon = plan_l3_lanes_with_domains(&cores_128, false, |c| c / 64);
        assert_eq!((xeon.l3_domains, xeon.total_lanes), (2, 16));
        assert_eq!(
            xeon.worker_is_lane_leader.iter().filter(|&&b| b).count(),
            16
        );

        let epyc = plan_l3_lanes_with_domains(&cores_128, true, |c| c / 8);
        assert_eq!((epyc.l3_domains, epyc.total_lanes), (16, 16));
        assert_eq!(
            epyc.worker_is_lane_leader.iter().filter(|&&b| b).count(),
            16
        );
        assert_eq!(epyc.compute_core_count, 32);
    }
}
