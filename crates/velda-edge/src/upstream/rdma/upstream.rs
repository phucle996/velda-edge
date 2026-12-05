use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use velda_connection_pool::{PoolConfig, PoolManager};
use velda_rdma::{
    RdmaChannel, RdmaConfig, RdmaConnector, RdmaError, RdmaSlabArena, RdmaSlabClass,
    RdmaSlabConfig, RdmaSlabLease, RdmaStream,
};

use crate::error::EdgeError;
use crate::upstream::lb::EdgeUpstream;
use crate::upstream::rdma::lease::{RdmaClientResource, RdmaLease};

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
        let pool = Arc::new(PoolManager::with_config(pool_config));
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

    pub fn with_arena(
        inner: EdgeUpstream,
        config: RdmaConfig,
        pool_config: PoolConfig,
        arena: Arc<RdmaSlabArena>,
    ) -> Self {
        let pool = Arc::new(PoolManager::with_config(pool_config));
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
        let idle_timeout = self.inner.timeouts().idle;
        let arena_pd = self.arena.pd();

        let (channel, endpoint, created_at, is_reused) = self
            .inner
            .execute(move |endpoint| {
                let pool = Arc::clone(&pool);
                let config = config.clone();
                let arena_pd = arena_pd.clone();
                async move {
                    if let Some(res) = pool.acquire_with_lifetime(&endpoint, idle_timeout, None) {
                        return Ok::<_, String>((res.channel, endpoint, res.created_at, true));
                    }

                    let fresh_channel =
                        RdmaConnector::connect_with_pd(endpoint.0, endpoint.1, &config, arena_pd)
                            .await
                            .map_err(|e| e.to_string())?;

                    Ok::<_, String>((fresh_channel, endpoint, Instant::now(), false))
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
            created_at,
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

    pub async fn acquire_stream(&self) -> Result<RdmaStream, EdgeError> {
        let lease = self.acquire().await?;
        Ok(lease.into_stream())
    }

    pub async fn prewarm_lane(&self, lane: usize, count: usize) {
        if let Ok(endpoint) = self.inner.select_endpoint() {
            let config = self.config.clone();
            let arena_pd = self.arena.pd();
            for _ in 0..count {
                if let Ok(channel) = RdmaConnector::connect_with_pd(
                    endpoint.0,
                    endpoint.1,
                    &config,
                    arena_pd.clone(),
                )
                .await
                {
                    self.pool.release_to_lane(
                        &endpoint,
                        lane,
                        RdmaClientResource {
                            channel,
                            created_at: Instant::now(),
                            last_used_at: Instant::now(),
                        },
                    );
                }
            }
        }
    }
}
