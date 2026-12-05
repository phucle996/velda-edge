#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryProfile {
    pub total_bytes: usize,
    pub source: &'static str,
}

impl MemoryProfile {
    #[inline]
    pub fn new(total_bytes: usize, source: &'static str) -> Self {
        Self {
            total_bytes,
            source,
        }
    }
}

fn parse_cgroup_v2_max(path: &str) -> Option<usize> {
    let content = std::fs::read_to_string(path).ok()?;
    let trimmed = content.trim();
    if trimmed == "max" {
        return None;
    }
    trimmed.parse::<usize>().ok().filter(|&b| b > 0)
}

pub fn probe_memory() -> MemoryProfile {
    if let Ok(cgroup_content) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in cgroup_content.lines() {
            let Some(raw_sub) = line.split(':').nth(2) else {
                continue;
            };
            let sub = raw_sub.trim_start_matches('/');
            if sub.is_empty() {
                continue;
            }
            if let Some(bytes) = parse_cgroup_v2_max(&format!("/sys/fs/cgroup/{sub}/memory.max")) {
                return MemoryProfile::new(bytes, "cgroup_v2");
            }
        }
    }

    if let Some(bytes) = parse_cgroup_v2_max("/sys/fs/cgroup/memory.max") {
        return MemoryProfile::new(bytes, "cgroup_v2");
    }

    if let Ok(content) = std::fs::read_to_string("/sys/fs/cgroup/memory/memory.limit_in_bytes")
        && let Ok(bytes) = content.trim().parse::<usize>()
        && bytes > 0
        && bytes < 0x7FFF_FFFF_FFFF_0000
    {
        return MemoryProfile::new(bytes, "cgroup_v1");
    }

    if let Ok(content) = std::fs::read_to_string("/proc/meminfo") {
        for line in content.lines() {
            let Some(rest) = line.strip_prefix("MemTotal:") else {
                continue;
            };
            if let Some(kb_str) = rest.split_whitespace().next()
                && let Ok(kb) = kb_str.parse::<usize>()
            {
                return MemoryProfile::new(kb.saturating_mul(1024), "proc_meminfo");
            }
        }
    }

    MemoryProfile::new(1024 * 1024 * 1024, "default_baseline")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_memory_valid() {
        let mem = probe_memory();
        assert!(mem.total_bytes >= 1024 * 1024);
        assert!(!mem.source.is_empty());
    }
}
