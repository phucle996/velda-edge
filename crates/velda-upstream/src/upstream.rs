use std::cell::{Cell, UnsafeCell};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use velda_core::Endpoint;
use velda_discovery::{Discovery, EndpointSet};
use velda_lb::{LoadBalancer, RoundRobin, SelectionContext};

use crate::health::{HealthConfig, HealthTracker};
use crate::outcome::UpstreamOutcome;

const TLS_LANE_CACHE_SIZE: usize = 16;

struct CachedLaneSlot {
    instance_id: u64,
    version: u64,
    discovery_gen: u64,
    endpoints: Option<Arc<[Endpoint]>>,
}

impl CachedLaneSlot {
    const fn empty() -> Self {
        Self {
            instance_id: 0,
            version: 0,
            discovery_gen: 0,
            endpoints: None,
        }
    }
}

thread_local! {
    static UPSTREAM_LANE_ID: Cell<usize> = const { Cell::new(usize::MAX) };
    static TLS_LANE_CACHE: UnsafeCell<[CachedLaneSlot; TLS_LANE_CACHE_SIZE]> = const {
        UnsafeCell::new([const { CachedLaneSlot::empty() }; TLS_LANE_CACHE_SIZE])
    };
}

#[inline(always)]
fn current_lane_id() -> usize {
    UPSTREAM_LANE_ID.with(|cell| {
        let mut id = cell.get();
        if id == usize::MAX {
            static NEXT_LANE: AtomicUsize = AtomicUsize::new(0);
            id = NEXT_LANE.fetch_add(1, Ordering::Relaxed);
            cell.set(id);
        }
        id
    })
}

#[derive(Debug)]
struct LaneEndpointSnapshot {
    endpoints: Arc<[Endpoint]>,
    generation: u64,
}

#[repr(align(64))]
struct LaneEndpointShard {
    snapshot: ArcSwap<LaneEndpointSnapshot>,
}

#[repr(align(64))]
struct AlignedVersion(AtomicU64);

struct LaneEndpointShards {
    version: AlignedVersion,
    shards: Box<[LaneEndpointShard]>,
    mask: usize,
}

impl LaneEndpointShards {
    fn push(&self, endpoints: &[Endpoint], generation: u64) {
        let snap = Arc::new(LaneEndpointSnapshot {
            endpoints: Arc::from(endpoints),
            generation,
        });
        for shard in &self.shards {
            shard.snapshot.store(Arc::clone(&snap));
        }
        // Release pairs with Acquire loads in TLS refresh so readers see `snap`.
        self.version.0.fetch_add(1, Ordering::Release);
    }
}

#[derive(Debug)]
struct DegradedSnapshot {
    discovery_gen: u64,
    health_epoch: u64,
    usable_endpoints: Arc<[Endpoint]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpstreamTimeouts {
    pub connect: Duration,
    pub idle: Duration,
    pub request: Option<Duration>,
}

impl UpstreamTimeouts {
    pub fn tcp(connect: Duration, idle: Duration) -> Self {
        Self {
            connect,
            idle,
            request: None,
        }
    }

    pub fn http(connect: Duration, idle: Duration, request: Duration) -> Self {
        Self {
            connect,
            idle,
            request: Some(request),
        }
    }
}

pub struct Upstream<LB: LoadBalancer = RoundRobin> {
    instance_id: u64,
    id: Arc<str>,
    protocol: Arc<str>,
    discovery: Arc<Discovery>,
    health: Arc<HealthTracker>,
    balancer: LB,
    timeouts: UpstreamTimeouts,
    safe_idle_ms: u64,
    lanes: Arc<LaneEndpointShards>,
    degraded_cache: ArcSwap<DegradedSnapshot>,
}

impl<LB: LoadBalancer> Upstream<LB> {
    pub fn new(
        id: impl AsRef<str>,
        protocol: impl Into<Arc<str>>,
        discovery: Arc<Discovery>,
        balancer: LB,
        timeouts: UpstreamTimeouts,
    ) -> Self {
        static NEXT_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);
        let instance_id = NEXT_INSTANCE_ID.fetch_add(1, Ordering::Relaxed);
        let lane_count = velda_core::hardware::global_hardware_topology()
            .worker_threads
            .max(1)
            .next_power_of_two();
        let initial_set = discovery.current_endpoints();
        let initial_snap = Arc::new(LaneEndpointSnapshot {
            endpoints: Arc::from(initial_set.all_endpoints()),
            generation: initial_set.generation(),
        });
        let shards: Vec<LaneEndpointShard> = (0..lane_count)
            .map(|_| LaneEndpointShard {
                snapshot: ArcSwap::from(Arc::clone(&initial_snap)),
            })
            .collect();
        let lanes = Arc::new(LaneEndpointShards {
            version: AlignedVersion(AtomicU64::new(1)),
            shards: shards.into_boxed_slice(),
            mask: lane_count - 1,
        });

        let weak_lanes = Arc::downgrade(&lanes);
        discovery.set_on_change(Arc::new(move |endpoints, gen_id| {
            if let Some(l) = weak_lanes.upgrade() {
                l.push(endpoints, gen_id);
            }
        }));

        Self {
            instance_id,
            id: Arc::from(id.as_ref()),
            protocol: protocol.into(),
            discovery,
            health: Arc::new(HealthTracker::new(HealthConfig::default())),
            balancer,
            timeouts,
            safe_idle_ms: u64::try_from(timeouts.idle.as_millis().saturating_mul(3) / 4)
                .unwrap_or(u64::MAX),
            lanes,
            degraded_cache: ArcSwap::from_pointee(DegradedSnapshot {
                discovery_gen: u64::MAX,
                health_epoch: u64::MAX,
                usable_endpoints: Arc::from([]),
            }),
        }
    }

    pub fn push_endpoints(&self, endpoints: &[Endpoint], generation: u64) {
        self.lanes.push(endpoints, generation);
    }

    #[inline(always)]
    fn with_thread_endpoints<R>(&self, f: impl FnOnce(&[Endpoint], u64) -> R) -> R {
        let ver = self.lanes.version.0.load(Ordering::Acquire);
        let slot_idx = (self.instance_id as usize) & (TLS_LANE_CACHE_SIZE - 1);
        TLS_LANE_CACHE.with(|cell| {
            // SAFETY: Single-threaded TLS cell; callback `f` never re-enters `with_thread_endpoints`,
            // and `slot_idx < TLS_LANE_CACHE_SIZE` due to power-of-two bitmask.
            let slots = unsafe { &mut *cell.get() };
            let slot = unsafe { slots.get_unchecked_mut(slot_idx) };
            if slot.instance_id != self.instance_id || slot.version != ver {
                self.refresh_tls_slot(slot);
            }
            let eps = slot.endpoints.as_deref().unwrap_or(&[]);
            f(eps, slot.discovery_gen)
        })
    }

    #[cold]
    #[inline(never)]
    fn refresh_tls_slot(&self, slot: &mut CachedLaneSlot) {
        let idx = current_lane_id() & self.lanes.mask;
        loop {
            let v1 = self.lanes.version.0.load(Ordering::Acquire);
            let snap = self.lanes.shards[idx].snapshot.load();
            let v2 = self.lanes.version.0.load(Ordering::Acquire);
            if v1 == v2 {
                slot.endpoints = Some(Arc::from(&*snap.endpoints));
                slot.discovery_gen = snap.generation;
                slot.version = v2;
                slot.instance_id = self.instance_id;
                return;
            }
            std::hint::spin_loop();
        }
    }

    #[inline(always)]
    fn clone_thread_endpoints(&self) -> (Arc<[Endpoint]>, u64) {
        let ver = self.lanes.version.0.load(Ordering::Acquire);
        let slot_idx = (self.instance_id as usize) & (TLS_LANE_CACHE_SIZE - 1);
        TLS_LANE_CACHE.with(|cell| {
            // SAFETY: Single-threaded TLS cell; no re-entrancy within `clone_thread_endpoints`,
            // and `slot_idx < TLS_LANE_CACHE_SIZE` due to power-of-two bitmask.
            let slots = unsafe { &mut *cell.get() };
            let slot = unsafe { slots.get_unchecked_mut(slot_idx) };
            if slot.instance_id != self.instance_id || slot.version != ver {
                self.refresh_tls_slot(slot);
            }
            let eps = slot
                .endpoints
                .as_ref()
                .map(Arc::clone)
                .unwrap_or_else(|| Arc::from([]));
            (eps, slot.discovery_gen)
        })
    }

    pub fn with_health_config(mut self, config: HealthConfig) -> Self {
        self.health = Arc::new(HealthTracker::new(config));
        self
    }

    pub fn with_health_tracker(mut self, tracker: Arc<HealthTracker>) -> Self {
        self.health = tracker;
        self
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[inline]
    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    #[inline]
    pub fn timeouts(&self) -> &UpstreamTimeouts {
        &self.timeouts
    }

    #[inline]
    pub fn safe_idle_ms(&self) -> u64 {
        self.safe_idle_ms
    }

    #[inline]
    pub fn current_endpoints(&self) -> Arc<EndpointSet> {
        self.discovery.current_endpoints()
    }

    #[inline]
    pub fn health(&self) -> &Arc<HealthTracker> {
        &self.health
    }

    pub fn prune_retired_endpoints(&self) {
        let current = self.discovery.current_endpoints();
        let active_addrs: HashSet<(u128, u16)> = current
            .all_endpoints()
            .iter()
            .map(|ep| (ep.ip, ep.port_be))
            .collect();
        self.health.prune_unregistered(&active_addrs);
    }

    pub fn spawn_maintenance_task(
        self: &Arc<Self>,
        interval: Duration,
    ) -> tokio::task::JoinHandle<()>
    where
        LB: 'static,
    {
        let upstream = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                upstream.prune_retired_endpoints();
            }
        })
    }

    #[inline]
    pub fn select_endpoint_with_context(
        &self,
        ctx: &SelectionContext<'_>,
    ) -> std::result::Result<(u128, u16), UpstreamOutcome> {
        self.with_thread_endpoints(|all_eps, current_gen| {
            if all_eps.is_empty() {
                return Err(UpstreamOutcome::NoEndpointsAvailable(Arc::clone(&self.id)));
            }

            let cached_degraded;
            let usable: &[Endpoint] = if !self.health.has_unhealthy() {
                all_eps
            } else {
                let current_epoch = self.health.epoch();
                cached_degraded = self.get_or_compile_degraded(all_eps, current_gen, current_epoch);
                if cached_degraded.is_empty() {
                    return Err(UpstreamOutcome::NoEndpointsAvailable(Arc::clone(&self.id)));
                }
                &cached_degraded[..]
            };

            let selected = self
                .balancer
                .select(usable, ctx)
                .ok_or_else(|| UpstreamOutcome::NoEndpointsAvailable(Arc::clone(&self.id)))?;

            Ok((selected.ip, selected.port_be))
        })
    }

    #[inline]
    pub fn select_endpoint(&self) -> std::result::Result<(u128, u16), UpstreamOutcome> {
        self.select_endpoint_with_context(&SelectionContext::NONE)
    }

    pub async fn execute<F, Fut, T, E>(
        &self,
        mut action: F,
    ) -> std::result::Result<T, UpstreamOutcome>
    where
        F: FnMut((u128, u16)) -> Fut,
        Fut: std::future::Future<Output = std::result::Result<T, E>>,
        E: std::fmt::Display,
    {
        let (all_eps_arc, current_gen) = self.clone_thread_endpoints();
        let all_eps: &[Endpoint] = &all_eps_arc;
        if all_eps.is_empty() {
            return Err(UpstreamOutcome::NoEndpointsAvailable(Arc::clone(&self.id)));
        }

        let cached_degraded;
        let usable: &[Endpoint] = if !self.health.has_unhealthy() {
            all_eps
        } else {
            let current_epoch = self.health.epoch();
            cached_degraded = self.get_or_compile_degraded(all_eps, current_gen, current_epoch);
            if cached_degraded.is_empty() {
                return Err(UpstreamOutcome::NoEndpointsAvailable(Arc::clone(&self.id)));
            }
            &cached_degraded[..]
        };

        let max_attempts = usable.len().min(2);
        let mut last_err = None;
        let mut candidate_slice = usable;
        let mut fallback_endpoints: Vec<Endpoint>;

        for _ in 0..max_attempts {
            let Some(selected) = self
                .balancer
                .select(candidate_slice, &SelectionContext::NONE)
            else {
                break;
            };

            let target_addr = (selected.ip, selected.port_be);
            match action(target_addr).await {
                Ok(val) => {
                    self.health.record_success(&target_addr);
                    return Ok(val);
                }
                Err(e) => {
                    self.health.record_failure(&target_addr);
                    last_err = Some(e.to_string());

                    fallback_endpoints = candidate_slice
                        .iter()
                        .filter(|ep| (ep.ip, ep.port_be) != target_addr)
                        .copied()
                        .collect();
                    candidate_slice = &fallback_endpoints[..];
                }
            }
        }

        Err(UpstreamOutcome::ConnectionFailed {
            ip: usable[0].ip,
            port_be: usable[0].port_be,
            reason: last_err.unwrap_or_else(|| "all candidate endpoints failed".into()),
        })
    }

    fn get_or_compile_degraded(
        &self,
        endpoints: &[Endpoint],
        current_gen: u64,
        current_epoch: u64,
    ) -> Arc<[Endpoint]> {
        let snapshot = self.degraded_cache.load();
        if snapshot.discovery_gen == current_gen && snapshot.health_epoch == current_epoch {
            return Arc::clone(&snapshot.usable_endpoints);
        }

        let compiled: Arc<[Endpoint]> = endpoints
            .iter()
            .filter(|ep| self.health.is_healthy(&(ep.ip, ep.port_be)))
            .copied()
            .collect();

        self.degraded_cache.store(Arc::new(DegradedSnapshot {
            discovery_gen: current_gen,
            health_epoch: current_epoch,
            usable_endpoints: Arc::clone(&compiled),
        }));

        compiled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn select_round_robin() {
        let discovery = Discovery::new_explicit(vec![
            Endpoint::from_v4([127, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([127, 0, 0, 1], 8081, 1),
        ]);

        let timeouts = UpstreamTimeouts::http(
            Duration::from_millis(500),
            Duration::from_secs(30),
            Duration::from_secs(5),
        );
        let upstream = Upstream::new(
            "users-service",
            "http1",
            discovery,
            RoundRobin::new(),
            timeouts,
        );

        assert_eq!(upstream.id(), "users-service");
        assert_eq!(upstream.protocol(), "http1");

        let s1 = upstream.select_endpoint().unwrap();
        let s2 = upstream.select_endpoint().unwrap();
        assert_ne!(s1, s2);
    }

    #[tokio::test]
    async fn execute_failover() {
        let ep1_raw = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2_raw = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep1 = (ep1_raw.ip, ep1_raw.port_be);
        let ep2 = (ep2_raw.ip, ep2_raw.port_be);

        let discovery = Discovery::new_explicit(vec![ep1_raw, ep2_raw]);

        let timeouts = UpstreamTimeouts::tcp(Duration::from_millis(500), Duration::from_secs(30));
        let upstream = Upstream::new("test-up", "tcp", discovery, RoundRobin::new(), timeouts)
            .with_health_config(HealthConfig::passive_only(1, Duration::from_secs(10)));

        let res = upstream
            .execute(|ep| async move {
                if ep == ep1 {
                    Err("connection refused")
                } else {
                    Ok("success")
                }
            })
            .await;

        assert_eq!(res.unwrap(), "success");
        assert!(!upstream.health().is_healthy(&ep1));
        assert!(upstream.health().is_healthy(&ep2));
    }

    #[tokio::test]
    async fn prune_retired() {
        let ep1_raw = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2_raw = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep2 = (ep2_raw.ip, ep2_raw.port_be);

        let discovery = Discovery::new_explicit(vec![ep1_raw, ep2_raw]);
        let timeouts = UpstreamTimeouts::tcp(Duration::from_millis(500), Duration::from_millis(10));
        let health_config = HealthConfig::passive_only(1, Duration::from_secs(10));
        let upstream = Arc::new(
            Upstream::new(
                "sweep-up",
                "tcp",
                discovery.clone(),
                RoundRobin::new(),
                timeouts,
            )
            .with_health_config(health_config),
        );

        upstream.health().record_failure(&ep2);
        assert!(upstream.health().has_record(&ep2));

        discovery.update_endpoints(vec![ep1_raw], 2);
        upstream.prune_retired_endpoints();
        assert!(!upstream.health().has_record(&ep2));
    }

    #[test]
    fn safe_idle_bounds() {
        let ep = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let up_max = Upstream::new(
            "max-idle",
            "tcp",
            Discovery::new_explicit(vec![ep]),
            RoundRobin::new(),
            UpstreamTimeouts::tcp(Duration::from_secs(1), Duration::MAX),
        );
        assert_eq!(up_max.safe_idle_ms(), u64::MAX);

        let up_u64 = Upstream::new(
            "u64-idle",
            "tcp",
            Discovery::new_explicit(vec![ep]),
            RoundRobin::new(),
            UpstreamTimeouts::tcp(Duration::from_secs(1), Duration::from_millis(u64::MAX)),
        );
        assert_eq!(up_u64.safe_idle_ms(), ((u64::MAX as u128 * 3) / 4) as u64);
    }
}
