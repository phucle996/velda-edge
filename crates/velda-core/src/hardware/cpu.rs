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
}
