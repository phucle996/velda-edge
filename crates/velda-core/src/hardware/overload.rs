use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverloadLevel {
    Normal = 0,
    Shedding = 1,
    Critical = 2,
}

impl OverloadLevel {
    #[inline(always)]
    pub const fn is_normal(&self) -> bool {
        matches!(self, Self::Normal)
    }

    #[inline(always)]
    pub const fn is_shedding(&self) -> bool {
        matches!(self, Self::Shedding | Self::Critical)
    }

    #[inline(always)]
    pub const fn is_critical(&self) -> bool {
        matches!(self, Self::Critical)
    }

    #[inline(always)]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            0 => Self::Normal,
            1 => Self::Shedding,
            _ => Self::Critical,
        }
    }

    #[inline(always)]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Shedding => "shedding",
            Self::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverloadConfig {
    pub shedding_high_watermark: f64,
    pub shedding_low_watermark: f64,
    pub critical_high_watermark: f64,
    pub critical_low_watermark: f64,
}

impl OverloadConfig {
    pub fn from_memory_bytes(total_bytes: usize) -> Self {
        let gb = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let shedding_high = (0.70 + (gb / 64.0) * 0.20).clamp(0.70, 0.90);
        let shedding_low = (shedding_high - 0.08).clamp(0.60, 0.85);
        let critical_high = (shedding_high + 0.08).clamp(0.80, 0.95);
        let critical_low = shedding_high;

        Self {
            shedding_high_watermark: shedding_high,
            shedding_low_watermark: shedding_low,
            critical_high_watermark: critical_high,
            critical_low_watermark: critical_low,
        }
    }
}

impl Default for OverloadConfig {
    fn default() -> Self {
        Self::from_memory_bytes(8 * 1024 * 1024 * 1024)
    }
}

#[derive(Debug)]
pub struct OverloadTracker {
    config: OverloadConfig,
    level: AtomicU8,
    total_memory_bytes: usize,
    current_memory_bytes: AtomicUsize,
}

impl Default for OverloadTracker {
    fn default() -> Self {
        Self::auto()
    }
}

impl OverloadTracker {
    pub fn new(config: OverloadConfig, total_memory_bytes: usize) -> Self {
        Self {
            config,
            level: AtomicU8::new(OverloadLevel::Normal as u8),
            total_memory_bytes: total_memory_bytes.max(1),
            current_memory_bytes: AtomicUsize::new(0),
        }
    }

    pub fn with_config(config: OverloadConfig) -> Self {
        let total = crate::hardware::global_hardware_topology().memory_bytes;
        Self::new(config, total)
    }

    pub fn auto() -> Self {
        let topology = crate::hardware::global_hardware_topology();
        let config = OverloadConfig::from_memory_bytes(topology.memory_bytes);
        Self::new(config, topology.memory_bytes)
    }

    #[inline(always)]
    pub fn level(&self) -> OverloadLevel {
        OverloadLevel::from_u8(self.level.load(Ordering::Relaxed))
    }

    #[inline(always)]
    pub fn is_shedding(&self) -> bool {
        self.level().is_shedding()
    }

    #[inline(always)]
    pub fn is_critical(&self) -> bool {
        self.level().is_critical()
    }

    #[inline(always)]
    pub fn current_memory_bytes(&self) -> usize {
        self.current_memory_bytes.load(Ordering::Relaxed)
    }

    #[inline(always)]
    pub fn total_memory_bytes(&self) -> usize {
        self.total_memory_bytes
    }

    pub fn update_with_usage(&self, current_bytes: usize) -> OverloadLevel {
        self.current_memory_bytes
            .store(current_bytes, Ordering::Relaxed);
        let ratio = current_bytes as f64 / self.total_memory_bytes as f64;
        let current_lvl = self.level();

        let new_lvl = match current_lvl {
            OverloadLevel::Normal => {
                if ratio >= self.config.critical_high_watermark {
                    OverloadLevel::Critical
                } else if ratio >= self.config.shedding_high_watermark {
                    OverloadLevel::Shedding
                } else {
                    OverloadLevel::Normal
                }
            }
            OverloadLevel::Shedding => {
                if ratio >= self.config.critical_high_watermark {
                    OverloadLevel::Critical
                } else if ratio <= self.config.shedding_low_watermark {
                    OverloadLevel::Normal
                } else {
                    OverloadLevel::Shedding
                }
            }
            OverloadLevel::Critical => {
                if ratio <= self.config.shedding_low_watermark {
                    OverloadLevel::Normal
                } else if ratio <= self.config.critical_low_watermark {
                    OverloadLevel::Shedding
                } else {
                    OverloadLevel::Critical
                }
            }
        };

        if new_lvl != current_lvl {
            self.level.store(new_lvl as u8, Ordering::Release);
        }

        new_lvl
    }

    pub fn sample_and_update(&self) -> OverloadLevel {
        self.update_with_usage(probe_memory_usage())
    }
}

#[derive(Debug)]
enum MemoryProbeSource {
    Cgroup(std::path::PathBuf),
    Statm,
    None,
}

static PROBE_SOURCE: OnceLock<MemoryProbeSource> = OnceLock::new();

fn resolve_memory_probe_source() -> MemoryProbeSource {
    if let Ok(cgroup_content) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in cgroup_content.lines() {
            let Some(raw_sub) = line.split(':').nth(2) else {
                continue;
            };
            let sub = raw_sub.trim_start_matches('/');
            if sub.is_empty() {
                continue;
            }
            let path = std::path::PathBuf::from(format!("/sys/fs/cgroup/{sub}/memory.current"));
            if path.exists() {
                return MemoryProbeSource::Cgroup(path);
            }
        }
    }

    let cgroup_v2 = std::path::Path::new("/sys/fs/cgroup/memory.current");
    if cgroup_v2.exists() {
        return MemoryProbeSource::Cgroup(cgroup_v2.to_path_buf());
    }

    let cgroup_v1 = std::path::Path::new("/sys/fs/cgroup/memory/memory.usage_in_bytes");
    if cgroup_v1.exists() {
        return MemoryProbeSource::Cgroup(cgroup_v1.to_path_buf());
    }

    if std::path::Path::new("/proc/self/statm").exists() {
        return MemoryProbeSource::Statm;
    }

    MemoryProbeSource::None
}

pub fn probe_memory_usage() -> usize {
    match PROBE_SOURCE.get_or_init(resolve_memory_probe_source) {
        MemoryProbeSource::Cgroup(path) => std::fs::read_to_string(path)
            .ok()
            .and_then(|c| c.trim().parse::<usize>().ok())
            .unwrap_or(0),
        MemoryProbeSource::Statm => std::fs::read_to_string("/proc/self/statm")
            .ok()
            .and_then(|c| c.split_whitespace().nth(1)?.parse::<usize>().ok())
            .map(|pages| pages.saturating_mul(4096))
            .unwrap_or(0),
        MemoryProbeSource::None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overload_hysteresis() {
        let config = OverloadConfig {
            shedding_high_watermark: 0.80,
            shedding_low_watermark: 0.70,
            critical_high_watermark: 0.90,
            critical_low_watermark: 0.85,
        };
        let tracker = OverloadTracker::new(config, 1_000_000_000);

        assert_eq!(
            tracker.update_with_usage(500_000_000),
            OverloadLevel::Normal
        );
        assert!(!tracker.is_shedding());

        assert_eq!(
            tracker.update_with_usage(820_000_000),
            OverloadLevel::Shedding
        );
        assert!(tracker.is_shedding());
        assert!(!tracker.is_critical());

        assert_eq!(
            tracker.update_with_usage(750_000_000),
            OverloadLevel::Shedding
        );
        assert_eq!(
            tracker.update_with_usage(680_000_000),
            OverloadLevel::Normal
        );

        assert_eq!(
            tracker.update_with_usage(920_000_000),
            OverloadLevel::Critical
        );
        assert!(tracker.is_critical());

        assert_eq!(
            tracker.update_with_usage(870_000_000),
            OverloadLevel::Critical
        );
        assert_eq!(
            tracker.update_with_usage(840_000_000),
            OverloadLevel::Shedding
        );
        assert_eq!(
            tracker.update_with_usage(600_000_000),
            OverloadLevel::Normal
        );
    }
}
