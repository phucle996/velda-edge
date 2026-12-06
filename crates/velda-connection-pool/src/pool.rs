use std::sync::Arc;
use std::time::Duration;

use velda_core::clock::coarse_millis;
use velda_core::memory::{OwnerId, register_global_owner};

use crate::config::{PoolConfig, PoolStats, optimal_max_idle_per_key, optimal_shard_count};
use crate::key::CompactPoolKey;
use crate::lane::{CorePool, current_thread_lane};
use crate::lease::{ConnectionLease, ExclusiveLease, SequentialLease, StreamLease};
use crate::multiplexed::MultiplexedPool;
use crate::profile::{ConnectionProfile, ReuseMode};
use crate::resource::PoolableResource;

pub struct PoolManager<K = CompactPoolKey, R = Box<dyn PoolableResource>>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub(crate) lanes: CorePool<K, R>,
    pub(crate) multiplexed: MultiplexedPool<K, R>,
    pub(crate) config: PoolConfig,
    pub(crate) max_lifetime_ms: Option<u64>,
}

impl<K: Eq + Clone, R: PoolableResource> Default for PoolManager<K, R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Clone, R: PoolableResource> PoolManager<K, R> {
    pub fn new() -> Self {
        Self::with_config(PoolConfig::default())
    }

    pub fn with_config(config: PoolConfig) -> Self {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(1);
        Self::with_config_and_workers(config, workers)
    }

    pub fn with_workers(workers: usize) -> Self {
        let config = PoolConfig {
            max_idle_per_key: optimal_max_idle_per_key(workers),
            ..Default::default()
        };
        Self::with_config_and_workers(config, workers)
    }

    pub fn with_config_and_workers(config: PoolConfig, workers: usize) -> Self {
        Self::with_config_and_shards(config, optimal_shard_count(workers))
    }

    pub fn with_config_and_owner(config: PoolConfig, owner: OwnerId) -> Self {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(1);
        Self::with_config_shards_and_owner(config, optimal_shard_count(workers), owner)
    }

    pub fn with_config_and_shards(config: PoolConfig, lane_count: usize) -> Self {
        Self::with_config_shards_and_owner(config, lane_count, register_global_owner("conn_pool"))
    }

    pub fn with_config_shards_and_owner(
        config: PoolConfig,
        lane_count: usize,
        owner: OwnerId,
    ) -> Self {
        let lanes = lane_count.max(1).next_power_of_two();
        let max_lifetime_ms = config.max_lifetime.map(crate::config::duration_to_ms_sat);
        Self {
            lanes: CorePool::with_owner(lanes, owner),
            multiplexed: MultiplexedPool::with_shards_and_owner(lanes, owner),
            config,
            max_lifetime_ms,
        }
    }

    #[inline]
    pub fn owner(&self) -> OwnerId {
        self.lanes.owner()
    }

    #[inline]
    pub fn multiplexed(&self) -> &MultiplexedPool<K, R> {
        &self.multiplexed
    }

    #[inline]
    pub fn config(&self) -> &PoolConfig {
        &self.config
    }

    #[inline]
    pub fn shard_count(&self) -> usize {
        self.lanes.lane_count()
    }

    pub fn has_pool(&self, key: &K) -> bool {
        for lane in self.lanes.all_lanes() {
            if lane.lock().contains_key(key) {
                return true;
            }
        }
        false
    }

    pub fn ensure_pool(&self, key: &K) -> bool {
        let lane = self.lanes.current_lane();
        lane.lock()
            .ensure_key(key.clone(), self.config.max_idle_per_key)
    }

    pub fn total_idle_conns(&self) -> usize {
        let mut count = 0;
        for lane in self.lanes.all_lanes() {
            count += lane.lock().total_idle();
        }
        count
    }

    pub fn total_pool_containers(&self) -> usize {
        let mut count = 0;
        for lane in self.lanes.all_lanes() {
            count += lane.lock().len();
        }
        count
    }

    pub fn stats(&self) -> PoolStats {
        let mut total = PoolStats::default();
        for lane in self.lanes.all_lanes() {
            total.hits += lane.hits();
            total.misses += lane.misses();
            total.releases += lane.releases();
            total.evictions += lane.evictions();
        }
        total
    }

    pub fn reset_stats(&self) {
        for lane in self.lanes.all_lanes() {
            lane.reset_stats();
        }
    }

    #[inline]
    pub fn idle_conns_for_lane(&self, key: &K, lane: usize) -> usize {
        self.lanes.lane(lane).lock().idle_for_key(key)
    }

    pub fn set_max_idle_per_key(&mut self, max_idle: usize) {
        self.config.max_idle_per_key = max_idle.max(1);
        for lane in self.lanes.all_lanes() {
            lane.lock().set_max_idle(self.config.max_idle_per_key);
        }
    }

    #[inline]
    pub fn acquire(&self, key: &K, idle_timeout: Duration) -> Option<R> {
        let safe_idle_cutoff_ms = crate::config::safe_idle_cutoff_ms(idle_timeout);
        self.acquire_with_safe_idle_ms(key, safe_idle_cutoff_ms, self.max_lifetime_ms)
    }

    #[inline]
    pub fn acquire_with_lifetime(
        &self,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> Option<R> {
        let safe_idle_cutoff_ms = crate::config::safe_idle_cutoff_ms(idle_timeout);
        let max_life_ms = max_lifetime.map(crate::config::duration_to_ms_sat);
        self.acquire_with_safe_idle_ms(key, safe_idle_cutoff_ms, max_life_ms)
    }

    pub fn acquire_with_safe_idle_ms(
        &self,
        key: &K,
        safe_idle_cutoff_ms: u64,
        max_life_ms: Option<u64>,
    ) -> Option<R> {
        let now_ms = coarse_millis();
        let local_lane = self.lanes.current_lane();

        while let Some(mut resource) =
            local_lane.pop_candidate(key, safe_idle_cutoff_ms, max_life_ms, now_ms)
        {
            if resource.is_healthy() {
                resource.touch_at_ms(now_ms);
                local_lane.record_hit();
                return Some(resource);
            }
            resource.close();
        }

        local_lane.record_miss();
        None
    }

    pub fn acquire_lease(
        self: &Arc<Self>,
        key: &K,
        idle_timeout: Duration,
    ) -> Option<SequentialLease<K, R>> {
        self.acquire_lease_with_lifetime(key, idle_timeout, self.config.max_lifetime)
    }

    pub fn acquire_lease_with_lifetime(
        self: &Arc<Self>,
        key: &K,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> Option<SequentialLease<K, R>> {
        let resource = self.acquire_with_lifetime(key, idle_timeout, max_lifetime)?;
        Some(SequentialLease::new(
            resource,
            key.clone(),
            Arc::clone(self),
            false,
        ))
    }

    pub fn release(&self, key: &K, mut resource: R, is_reusable: bool, is_draining: bool) {
        if !is_reusable || is_draining || !resource.is_healthy() {
            resource.close();
            return;
        }

        let lane = current_thread_lane();
        self.push_to_lane(key, lane, resource);
    }

    pub fn release_to_lane(&self, key: &K, lane: usize, mut resource: R) {
        if !resource.is_healthy() {
            resource.close();
            return;
        }

        self.push_to_lane(key, lane, resource);
    }

    #[inline]
    fn push_to_lane(&self, key: &K, lane: usize, resource: R) {
        let core_lane = self.lanes.lane(lane);
        let evicted =
            core_lane
                .lock()
                .push_warm(key.clone(), self.config.max_idle_per_key, resource);
        core_lane.record_release();
        if evicted {
            core_lane.record_evictions(1);
        }
    }

    pub fn acquire_random_from_lane(
        &self,
        key: &K,
        lane: usize,
        idle_timeout: Duration,
        seed: u32,
    ) -> Option<R> {
        let safe_idle_cutoff_ms = crate::config::safe_idle_cutoff_ms(idle_timeout);
        self.acquire_random_from_lane_ms(key, lane, safe_idle_cutoff_ms, seed)
    }

    pub fn acquire_random_from_lane_ms(
        &self,
        key: &K,
        lane: usize,
        safe_idle_cutoff_ms: u64,
        seed: u32,
    ) -> Option<R> {
        let now_ms = coarse_millis();
        let core_lane = self.lanes.lane(lane);
        while let Some(mut resource) = core_lane.lock().pop_random_candidate(
            key,
            safe_idle_cutoff_ms,
            self.max_lifetime_ms,
            now_ms,
            seed,
        ) {
            if resource.is_healthy() {
                resource.touch_at_ms(now_ms);
                core_lane.record_hit();
                return Some(resource);
            }
            resource.close();
        }
        None
    }

    pub fn drain_endpoint_from_lane(&self, key: &K, lane: usize) -> usize {
        self.lanes.lane(lane).lock().remove_key(key)
    }

    pub fn drain_key(&self, key: &K) -> usize {
        let mut drained = 0;
        for lane in self.lanes.all_lanes() {
            drained += lane.lock().remove_key(key);
        }
        drained += self.multiplexed.drain_matching(|k| k == key);
        drained
    }

    pub fn drain_matching(&self, predicate: impl Fn(&K) -> bool) -> usize {
        let mut total_drained = 0;
        for lane in self.lanes.all_lanes() {
            total_drained += lane.lock().drain_matching(&predicate);
        }
        total_drained += self.multiplexed.drain_matching(&predicate);
        total_drained
    }

    pub fn clear(&self) {
        for lane in self.lanes.all_lanes() {
            lane.lock().clear();
        }
        self.multiplexed.drain_matching(|_| true);
    }

    pub fn evict_expired_lane(&self, lane: usize, idle_timeout: Duration) -> usize {
        self.evict_expired_lane_with_lifetime(lane, idle_timeout, self.config.max_lifetime)
    }

    pub fn evict_expired_lane_with_lifetime(
        &self,
        lane: usize,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> usize {
        let core_lane = self.lanes.lane(lane);
        let lane_evicted = core_lane.lock().evict_expired(idle_timeout, max_lifetime);
        core_lane.record_evictions(lane_evicted as u64);
        lane_evicted + self.multiplexed.evict_idle_lane(lane, idle_timeout)
    }

    pub fn prune_empty_lane(&self, lane: usize, empty_ttl: Duration) -> usize {
        self.lanes.lane(lane).lock().prune_empty(empty_ttl)
    }

    pub fn evict_expired(&self, idle_timeout: Duration) -> usize {
        self.evict_expired_with_lifetime(idle_timeout, self.config.max_lifetime)
    }

    pub fn evict_expired_with_lifetime(
        &self,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> usize {
        let mut total_evicted = 0;
        for lane in self.lanes.all_lanes() {
            let lane_evicted = lane.lock().evict_expired(idle_timeout, max_lifetime);
            lane.record_evictions(lane_evicted as u64);
            total_evicted += lane_evicted;
        }
        total_evicted += self.multiplexed.evict_idle(idle_timeout);
        total_evicted
    }

    pub fn prune_empty_pools(&self, empty_ttl: Duration) -> usize {
        let mut pruned = 0;
        for lane in self.lanes.all_lanes() {
            pruned += lane.lock().prune_empty(empty_ttl);
        }
        pruned
    }
}

impl<R: PoolableResource> PoolManager<CompactPoolKey, R> {
    pub fn acquire_profile(
        self: &Arc<Self>,
        profile: &ConnectionProfile,
    ) -> Option<ConnectionLease<CompactPoolKey, R>> {
        match profile.reuse_mode {
            ReuseMode::Multiplexed => {
                let lane = self.lanes.current_lane();
                if let Some(stream_lease) = self
                    .multiplexed
                    .acquire_stream(&profile.key, profile.idle_timeout)
                {
                    lane.record_hit();
                    Some(ConnectionLease::Multiplexed(stream_lease))
                } else {
                    lane.record_miss();
                    None
                }
            }
            ReuseMode::Sequential => {
                let res = self.acquire_with_lifetime(
                    &profile.key,
                    profile.idle_timeout,
                    profile.max_lifetime,
                )?;
                Some(ConnectionLease::Sequential(SequentialLease::new(
                    res,
                    profile.key,
                    Arc::clone(self),
                    false,
                )))
            }
            ReuseMode::Exclusive => {
                let res = self.acquire_with_lifetime(
                    &profile.key,
                    profile.idle_timeout,
                    profile.max_lifetime,
                )?;
                let lease = ExclusiveLease::with_pool(res, profile.key, Arc::clone(self), false);
                Some(ConnectionLease::Exclusive(lease))
            }
        }
    }

    pub fn register_profile(
        self: &Arc<Self>,
        profile: &ConnectionProfile,
        resource: R,
    ) -> ConnectionLease<CompactPoolKey, R> {
        let lane = self.lanes.current_lane();
        lane.record_release();

        match profile.reuse_mode {
            ReuseMode::Multiplexed => {
                let stream_lease = self.multiplexed.register(
                    profile.key,
                    resource,
                    profile.max_concurrent_streams,
                );
                ConnectionLease::Multiplexed(stream_lease)
            }
            ReuseMode::Sequential => ConnectionLease::Sequential(SequentialLease::new(
                resource,
                profile.key,
                Arc::clone(self),
                false,
            )),
            ReuseMode::Exclusive => {
                let lease =
                    ExclusiveLease::with_pool(resource, profile.key, Arc::clone(self), false);
                ConnectionLease::Exclusive(lease)
            }
        }
    }

    pub fn acquire_stream(&self, profile: &ConnectionProfile) -> Option<StreamLease<R>> {
        let lane = self.lanes.current_lane();
        if let Some(stream) = self
            .multiplexed
            .acquire_stream(&profile.key, profile.idle_timeout)
        {
            lane.record_hit();
            Some(stream)
        } else {
            lane.record_miss();
            None
        }
    }

    pub fn register_multiplexed(&self, profile: &ConnectionProfile, resource: R) -> StreamLease<R> {
        let lane = self.lanes.current_lane();
        lane.record_release();
        self.multiplexed
            .register(profile.key, resource, profile.max_concurrent_streams)
    }

    pub fn acquire_by_value(&self, profile: &ConnectionProfile) -> Option<R> {
        assert!(
            profile.reuse_mode != ReuseMode::Multiplexed,
            "Multiplexed connections cannot be checked out by-value; use acquire_profile or acquire_stream"
        );
        self.acquire_with_lifetime(&profile.key, profile.idle_timeout, profile.max_lifetime)
    }

    pub fn release_by_value(
        &self,
        profile: &ConnectionProfile,
        resource: R,
        is_reusable: bool,
        is_draining: bool,
    ) {
        match profile.reuse_mode {
            ReuseMode::Sequential | ReuseMode::Exclusive => {
                self.release(&profile.key, resource, is_reusable, is_draining);
            }
            ReuseMode::Multiplexed => {
                if !is_reusable || is_draining || !resource.is_healthy() {
                    let mut res = resource;
                    res.close();
                }
            }
        }
    }
}
