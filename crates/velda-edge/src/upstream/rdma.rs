use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use velda_connection_pool::{PoolConfig, PoolManager, PoolableResource};
use velda_core::clock::coarse_millis;
use velda_rdma::channel::{RdmaReceiver, RdmaSender};
use velda_rdma::{
    RdmaChannel, RdmaConfig, RdmaConnector, RdmaError, RdmaSlabArena, RdmaSlabClass,
    RdmaSlabConfig, RdmaSlabLease,
};

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;

#[derive(Clone)]
pub struct RdmaClientResource {
    pub channel: RdmaChannel,
    pub created_at_ms: u64,
    pub last_used_at_ms: u64,
}

impl PoolableResource for RdmaClientResource {
    fn is_healthy(&self) -> bool {
        self.channel.is_healthy()
    }

    fn close(&mut self) {
        self.channel.mark_broken();
    }

    fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    fn last_used_at_ms(&self) -> u64 {
        self.last_used_at_ms
    }

    fn touch(&mut self) {
        self.last_used_at_ms = coarse_millis();
    }

    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_at_ms = now_ms;
    }
}

impl std::fmt::Debug for RdmaClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdmaClientResource")
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

pub struct RdmaLease {
    pub(crate) channel: Option<RdmaChannel>,
    pub(crate) endpoint: (u128, u16),
    pub(crate) pool: Arc<PoolManager<(u128, u16), RdmaClientResource>>,
    pub(crate) reusable: AtomicBool,
    pub is_reused: bool,
    pub(crate) created_at_ms: u64,
}

impl Deref for RdmaLease {
    type Target = RdmaChannel;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.channel.as_ref().expect("RdmaLease channel missing")
    }
}

impl DerefMut for RdmaLease {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.channel.as_mut().expect("RdmaLease channel missing")
    }
}

impl Drop for RdmaLease {
    fn drop(&mut self) {
        if self.reusable.load(Ordering::Acquire)
            && let Some(channel) = self.channel.take()
        {
            if !channel.is_healthy() {
                return;
            }
            self.pool.release(
                &self.endpoint,
                RdmaClientResource {
                    channel,
                    created_at_ms: self.created_at_ms,
                    last_used_at_ms: coarse_millis(),
                },
                true,
                false,
            );
        }
    }
}

impl RdmaLease {
    #[inline(always)]
    pub fn endpoint(&self) -> (u128, u16) {
        self.endpoint
    }

    pub fn mark_broken(&self) {
        self.reusable.store(false, Ordering::Release);
    }

    pub fn split(&self) -> (RdmaSender, RdmaReceiver) {
        self.channel
            .as_ref()
            .expect("RdmaLease channel missing")
            .split()
    }
}

pub struct RdmaUpstream {
    pub inner: EdgeUpstream,
    pub config: RdmaConfig,
    pub pool: Arc<PoolManager<(u128, u16), RdmaClientResource>>,
    pub arena: Arc<RdmaSlabArena>,
}

impl std::fmt::Debug for RdmaUpstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdmaUpstream")
            .field("id", &self.id())
            .finish()
    }
}

impl RdmaUpstream {
    pub fn new(inner: EdgeUpstream, config: RdmaConfig, pool_config: PoolConfig) -> Self {
        let pool = Arc::new(PoolManager::with_config_and_owner(
            pool_config,
            velda_core::memory::register_global_owner("conn_pool:rdma"),
        ));
        let arena = Arc::new(
            RdmaSlabArena::new_auto(&config, RdmaSlabConfig::default()).unwrap_or_else(|e| {
                if config.force_mock || cfg!(test) {
                    RdmaSlabArena::new_mock(RdmaSlabConfig::default())
                        .expect("Failed to initialize mock RDMA slab arena")
                } else {
                    panic!(
                        "FATAL: Failed to initialize hardware RDMA slab arena in production: {e}"
                    );
                }
            }),
        );
        Self {
            inner,
            config,
            pool,
            arena,
        }
    }

    #[inline(always)]
    pub fn lease_slab(&self, class: RdmaSlabClass) -> Result<RdmaSlabLease, RdmaError> {
        self.arena.acquire(class)
    }

    #[inline(always)]
    pub fn lease_slab_for_size(&self, size: usize) -> Result<RdmaSlabLease, RdmaError> {
        self.arena.acquire_for_size(size)
    }

    #[inline(always)]
    pub fn id(&self) -> &str {
        self.inner.id()
    }

    pub async fn acquire(&self) -> Result<RdmaLease, EdgeError> {
        let pool = Arc::clone(&self.pool);
        let config = self.config.clone();
        let safe_idle_ms = self.inner.safe_idle_ms();
        let arena_pd = self.arena.pd();

        let (channel, endpoint, created_at_ms, is_reused) = self
            .inner
            .execute(move |endpoint| {
                let pool = Arc::clone(&pool);
                let config = config.clone();
                let arena_pd = arena_pd.clone();
                async move {
                    if let Some(res) = pool.acquire_with_safe_idle_ms(&endpoint, safe_idle_ms, None)
                    {
                        return Ok::<_, String>((res.channel, endpoint, res.created_at_ms, true));
                    }

                    let fresh_channel =
                        RdmaConnector::connect_with_pd(endpoint.0, endpoint.1, &config, arena_pd)
                            .await
                            .map_err(|e| e.to_string())?;

                    Ok::<_, String>((fresh_channel, endpoint, coarse_millis(), false))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(RdmaLease {
            channel: Some(channel),
            endpoint,
            pool: Arc::clone(&self.pool),
            reusable: AtomicBool::new(true),
            is_reused,
            created_at_ms,
        })
    }

    #[inline(always)]
    pub fn idle_conns_for_lane(&self, endpoint: &(u128, u16), lane: usize) -> usize {
        self.pool.idle_conns_for_lane(endpoint, lane)
    }

    pub async fn acquire_fresh(&self) -> Result<RdmaChannel, EdgeError> {
        let config = self.config.clone();
        let arena_pd = self.arena.pd();

        let (channel, _) = self
            .inner
            .execute(move |endpoint| {
                let config = config.clone();
                let arena_pd = arena_pd.clone();
                async move {
                    let fresh =
                        RdmaConnector::connect_with_pd(endpoint.0, endpoint.1, &config, arena_pd)
                            .await
                            .map_err(|e| e.to_string())?;

                    Ok::<_, String>((fresh, endpoint))
                }
            })
            .await
            .map_err(|e| EdgeError::Upstream(e.to_string()))?;

        Ok(channel)
    }

    pub async fn prewarm_lane(&self, lane: usize, count: usize) {
        let Ok(endpoint) = self.inner.select_endpoint() else {
            return;
        };
        let arena_pd = self.arena.pd();
        for _ in 0..count {
            if let Ok(channel) = RdmaConnector::connect_with_pd(
                endpoint.0,
                endpoint.1,
                &self.config,
                arena_pd.clone(),
            )
            .await
            {
                let now_ms = coarse_millis();
                self.pool.release_to_lane(
                    &endpoint,
                    lane,
                    RdmaClientResource {
                        channel,
                        created_at_ms: now_ms,
                        last_used_at_ms: now_ms,
                    },
                );
            }
        }
    }

    pub fn reclaim_lane(&self, lane: usize) {
        let _ = self
            .pool
            .evict_expired_lane(lane, self.inner.timeouts().idle);
        let _ = self
            .pool
            .prune_empty_lane(lane, std::time::Duration::from_secs(60));
    }
}
