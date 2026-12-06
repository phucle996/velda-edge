use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;

static PROCESS_START: LazyLock<Instant> = LazyLock::new(Instant::now);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassiveHealthConfig {
    pub enabled: bool,
    pub max_consecutive_failures: u32,
    pub cooldown: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveHealthConfig {
    pub enabled: bool,
    pub interval: Duration,
    pub timeout: Duration,
    pub unhealthy_threshold: u32,
    pub healthy_threshold: u32,
    pub check_type: String,
    pub path: Option<String>,
    pub expected_statuses: Vec<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HealthConfig {
    pub passive: Option<PassiveHealthConfig>,
    pub active: Option<ActiveHealthConfig>,
}

impl HealthConfig {
    pub fn passive_only(max_consecutive_failures: u32, cooldown: Duration) -> Self {
        Self {
            passive: Some(PassiveHealthConfig {
                enabled: true,
                max_consecutive_failures,
                cooldown,
            }),
            active: None,
        }
    }
}

#[derive(Debug)]
struct EndpointHealthRecord {
    consecutive_failures: AtomicU32,
    unhealthy_since_ms: AtomicU64,
    active_healthy: AtomicBool,
    active_consecutive_successes: AtomicU32,
    active_consecutive_failures: AtomicU32,
}

impl EndpointHealthRecord {
    fn new() -> Self {
        Self {
            consecutive_failures: AtomicU32::new(0),
            unhealthy_since_ms: AtomicU64::new(0),
            active_healthy: AtomicBool::new(true),
            active_consecutive_successes: AtomicU32::new(0),
            active_consecutive_failures: AtomicU32::new(0),
        }
    }
}

#[derive(Debug)]
pub struct HealthTracker {
    config: HealthConfig,
    records: ArcSwap<HashMap<(u128, u16), Arc<EndpointHealthRecord>>>,
    registration_lock: Mutex<()>,
    unhealthy_count: AtomicU32,
    epoch: AtomicU64,
}

impl HealthTracker {
    pub fn new(config: HealthConfig) -> Self {
        Self {
            config,
            records: ArcSwap::from_pointee(HashMap::new()),
            registration_lock: Mutex::new(()),
            unhealthy_count: AtomicU32::new(0),
            epoch: AtomicU64::new(0),
        }
    }

    pub fn config(&self) -> &HealthConfig {
        &self.config
    }

    #[inline]
    pub fn has_unhealthy(&self) -> bool {
        self.unhealthy_count.load(Ordering::Relaxed) > 0
    }

    #[inline]
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    #[inline]
    fn decrement_unhealthy(&self) {
        let mut current = self.unhealthy_count.load(Ordering::Acquire);
        while current > 0 {
            match self.unhealthy_count.compare_exchange_weak(
                current,
                current - 1,
                Ordering::Release,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }

    fn get_or_create(&self, addr: &(u128, u16)) -> Arc<EndpointHealthRecord> {
        let current = self.records.load();
        if let Some(record) = current.get(addr) {
            return Arc::clone(record);
        }

        let _guard = self.registration_lock.lock().unwrap();
        let current = self.records.load();
        if let Some(record) = current.get(addr) {
            return Arc::clone(record);
        }

        let mut new_map = (**current).clone();
        let record = Arc::new(EndpointHealthRecord::new());
        new_map.insert(*addr, Arc::clone(&record));
        self.records.store(Arc::new(new_map));
        record
    }

    pub fn prune_unregistered(&self, active_addrs: &HashSet<(u128, u16)>) {
        let current = self.records.load();
        if current.keys().all(|addr| active_addrs.contains(addr)) {
            return;
        }

        let _guard = self.registration_lock.lock().unwrap();
        let current = self.records.load();
        let mut new_map = HashMap::new();
        let mut removed_unhealthy = 0u32;

        for (addr, record) in current.iter() {
            if active_addrs.contains(addr) {
                new_map.insert(*addr, Arc::clone(record));
                continue;
            }
            if record.unhealthy_since_ms.load(Ordering::Relaxed) > 0 {
                removed_unhealthy += 1;
            }
            if !record.active_healthy.load(Ordering::Relaxed) {
                removed_unhealthy += 1;
            }
        }

        self.records.store(Arc::new(new_map));
        for _ in 0..removed_unhealthy {
            self.decrement_unhealthy();
        }
        self.epoch.fetch_add(1, Ordering::Release);
    }

    #[inline]
    pub fn has_record(&self, addr: &(u128, u16)) -> bool {
        self.records.load().contains_key(addr)
    }

    #[inline]
    pub fn records_count(&self) -> usize {
        self.records.load().len()
    }

    pub fn record_success(&self, addr: &(u128, u16)) {
        let current = self.records.load();
        let Some(record) = current.get(addr) else {
            return;
        };

        record.consecutive_failures.store(0, Ordering::Release);

        if record.unhealthy_since_ms.load(Ordering::Relaxed) == 0 {
            return;
        }
        if record.unhealthy_since_ms.swap(0, Ordering::AcqRel) > 0 {
            self.decrement_unhealthy();
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }

    pub fn record_failure(&self, addr: &(u128, u16)) {
        let Some(ref passive_cfg) = self.config.passive else {
            return;
        };
        if !passive_cfg.enabled {
            return;
        }

        let record = self.get_or_create(addr);
        let fails = record.consecutive_failures.fetch_add(1, Ordering::AcqRel) + 1;
        if fails < passive_cfg.max_consecutive_failures {
            return;
        }
        let now_ms = u64::try_from(PROCESS_START.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        if record
            .unhealthy_since_ms
            .compare_exchange(0, now_ms, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            self.unhealthy_count.fetch_add(1, Ordering::Release);
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }

    pub fn record_active_result(&self, addr: &(u128, u16), success: bool) {
        let Some(ref active_cfg) = self.config.active else {
            return;
        };
        if !active_cfg.enabled {
            return;
        }

        let record = self.get_or_create(addr);
        if !success {
            record
                .active_consecutive_successes
                .store(0, Ordering::Release);
            let fails = record
                .active_consecutive_failures
                .fetch_add(1, Ordering::AcqRel)
                + 1;
            if fails >= active_cfg.unhealthy_threshold
                && record.active_healthy.swap(false, Ordering::AcqRel)
            {
                self.unhealthy_count.fetch_add(1, Ordering::Release);
                self.epoch.fetch_add(1, Ordering::Release);
            }
            return;
        }

        record
            .active_consecutive_failures
            .store(0, Ordering::Release);
        let succ = record
            .active_consecutive_successes
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        if succ < active_cfg.healthy_threshold {
            return;
        }

        let mut state_changed = false;
        if !record.active_healthy.swap(true, Ordering::AcqRel) {
            self.decrement_unhealthy();
            state_changed = true;
        }

        record.consecutive_failures.store(0, Ordering::Release);
        if record.unhealthy_since_ms.swap(0, Ordering::AcqRel) > 0 {
            self.decrement_unhealthy();
            state_changed = true;
        }

        if state_changed {
            self.epoch.fetch_add(1, Ordering::Release);
        }
    }

    pub fn is_healthy(&self, addr: &(u128, u16)) -> bool {
        let current = self.records.load();
        let Some(record) = current.get(addr) else {
            return true;
        };

        if let Some(ref active_cfg) = self.config.active
            && active_cfg.enabled
            && !record.active_healthy.load(Ordering::Acquire)
        {
            return false;
        }

        let Some(ref passive_cfg) = self.config.passive else {
            return true;
        };
        if !passive_cfg.enabled {
            return true;
        }

        if record.consecutive_failures.load(Ordering::Acquire)
            < passive_cfg.max_consecutive_failures
        {
            return true;
        }

        let since_ms = record.unhealthy_since_ms.load(Ordering::Acquire);
        if since_ms == 0 {
            return true;
        }

        let now_ms = u64::try_from(PROCESS_START.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let cooldown_ms = u64::try_from(passive_cfg.cooldown.as_millis()).unwrap_or(u64::MAX);
        now_ms.saturating_sub(since_ms) >= cooldown_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_recovery() {
        let config = HealthConfig::passive_only(2, Duration::from_millis(50));
        let tracker = HealthTracker::new(config);
        let ep: (u128, u16) = (
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            8080u16.to_be(),
        );

        assert!(tracker.is_healthy(&ep));
        tracker.record_failure(&ep);
        assert!(tracker.is_healthy(&ep));

        tracker.record_failure(&ep);
        assert!(!tracker.is_healthy(&ep));

        std::thread::sleep(Duration::from_millis(60));
        assert!(tracker.is_healthy(&ep));

        tracker.record_success(&ep);
        assert!(tracker.is_healthy(&ep));
    }

    #[test]
    fn active_recovery() {
        let config = HealthConfig {
            passive: None,
            active: Some(ActiveHealthConfig {
                enabled: true,
                interval: Duration::from_secs(1),
                timeout: Duration::from_millis(500),
                unhealthy_threshold: 2,
                healthy_threshold: 2,
                check_type: "http".into(),
                path: Some("/healthz".into()),
                expected_statuses: vec![200],
            }),
        };
        let tracker = HealthTracker::new(config);
        let ep: (u128, u16) = (
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            8081u16.to_be(),
        );

        assert!(tracker.is_healthy(&ep));
        tracker.record_active_result(&ep, false);
        assert!(tracker.is_healthy(&ep));
        tracker.record_active_result(&ep, false);
        assert!(!tracker.is_healthy(&ep));

        tracker.record_active_result(&ep, true);
        assert!(!tracker.is_healthy(&ep));
        tracker.record_active_result(&ep, true);
        assert!(tracker.is_healthy(&ep));
    }

    #[test]
    fn prune_no_underflow() {
        let config = HealthConfig::passive_only(1, Duration::from_secs(60));
        let tracker = HealthTracker::new(config);
        let ep1: (u128, u16) = (
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            9001u16.to_be(),
        );
        let ep2: (u128, u16) = (
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            9002u16.to_be(),
        );

        tracker.record_failure(&ep1);
        tracker.record_failure(&ep2);
        assert!(!tracker.is_healthy(&ep1));
        assert!(!tracker.is_healthy(&ep2));
        assert!(tracker.has_unhealthy());

        let mut active = HashSet::new();
        active.insert(ep2);
        tracker.prune_unregistered(&active);

        let records = tracker.records.load();
        assert!(!records.contains_key(&ep1));
        assert!(records.contains_key(&ep2));
        assert!(tracker.has_unhealthy());

        tracker.record_success(&ep2);
        assert!(!tracker.has_unhealthy());

        tracker.record_success(&ep2);
        tracker.record_success(&ep2);
        assert_eq!(tracker.unhealthy_count.load(Ordering::Relaxed), 0);
        assert!(!tracker.has_unhealthy());
    }

    #[test]
    fn active_passive_sync() {
        let config = HealthConfig {
            passive: Some(PassiveHealthConfig {
                enabled: true,
                max_consecutive_failures: 2,
                cooldown: Duration::from_secs(60),
            }),
            active: Some(ActiveHealthConfig {
                enabled: true,
                interval: Duration::from_secs(1),
                timeout: Duration::from_millis(500),
                unhealthy_threshold: 1,
                healthy_threshold: 1,
                check_type: "http".into(),
                path: Some("/healthz".into()),
                expected_statuses: vec![200],
            }),
        };
        let tracker = HealthTracker::new(config);
        let ep: (u128, u16) = (
            velda_core::lut::ip::v4_to_u128(0x7F00_0001),
            8085u16.to_be(),
        );

        assert!(tracker.is_healthy(&ep));
        assert!(!tracker.has_unhealthy());

        tracker.record_failure(&ep);
        assert!(tracker.is_healthy(&ep));
        tracker.record_failure(&ep);
        assert!(!tracker.is_healthy(&ep));
        assert!(tracker.has_unhealthy());

        tracker.record_active_result(&ep, true);
        assert!(tracker.is_healthy(&ep));
        assert!(!tracker.has_unhealthy());

        tracker.record_active_result(&ep, false);
        assert!(!tracker.is_healthy(&ep));
        assert!(tracker.has_unhealthy());

        tracker.record_active_result(&ep, true);
        assert!(tracker.is_healthy(&ep));
        assert!(!tracker.has_unhealthy());
    }
}
