pub mod cluster;
pub mod config;
pub mod lease;
pub mod standalone;

pub use cluster::{RedisClusterPool, SlotMap, crc16_slot};
pub use config::{RedisEtpConfig, RedisMode};
pub use lease::RedisLease;
pub use standalone::RedisStandalonePool;

use std::fmt;
use std::sync::Arc;

use crate::config::EtpEntryConfig;
use crate::error::EtpError;

#[derive(Debug, Clone)]
pub enum RedisBranch {
    Standalone(Arc<RedisStandalonePool>),
    Cluster(Arc<RedisClusterPool>),
}

pub struct RedisEtp {
    pub config: RedisEtpConfig,
    pub branch: RedisBranch,
}

impl fmt::Debug for RedisEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisEtp")
            .field("id", &self.config.id)
            .field("mode", &self.config.mode)
            .field("branch", &self.branch)
            .finish()
    }
}

impl RedisEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = RedisEtpConfig::from_entry(entry)?;
        Self::new(config)
    }

    pub fn new(config: RedisEtpConfig) -> Result<Self, EtpError> {
        let branch = match config.mode {
            RedisMode::Standalone => {
                RedisBranch::Standalone(Arc::new(RedisStandalonePool::from_config(&config)?))
            }
            RedisMode::Cluster => {
                RedisBranch::Cluster(Arc::new(RedisClusterPool::new(config.clone())?))
            }
        };
        Ok(Self { config, branch })
    }

    #[inline(always)]
    pub const fn is_cluster(&self) -> bool {
        matches!(self.branch, RedisBranch::Cluster(_))
    }

    #[inline]
    pub fn standalone(&self) -> Option<&Arc<RedisStandalonePool>> {
        match &self.branch {
            RedisBranch::Standalone(pool) => Some(pool),
            RedisBranch::Cluster(_) => None,
        }
    }

    #[inline]
    pub fn cluster(&self) -> Option<&Arc<RedisClusterPool>> {
        match &self.branch {
            RedisBranch::Cluster(pool) => Some(pool),
            RedisBranch::Standalone(_) => None,
        }
    }

    pub async fn warm_lane(&self, lane_idx: usize) -> Result<(), EtpError> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.warm_lane(lane_idx).await,
            RedisBranch::Cluster(pool) => pool.warm_lane(lane_idx).await,
        }
    }

    #[inline]
    pub fn reclaim_lane(&self, lane_idx: usize) -> usize {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.reclaim_lane(lane_idx),
            RedisBranch::Cluster(pool) => pool.reclaim_lane(lane_idx),
        }
    }

    #[inline]
    pub fn try_acquire(&self) -> Option<RedisLease> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.try_acquire(),
            RedisBranch::Cluster(pool) => pool.try_acquire_any(),
        }
    }

    #[inline]
    pub async fn acquire(&self) -> Result<RedisLease, EtpError> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.acquire().await,
            RedisBranch::Cluster(pool) => pool.acquire_any().await,
        }
    }

    #[inline]
    pub fn cluster_node_for_slot(&self, slot: u16) -> Option<usize> {
        match &self.branch {
            RedisBranch::Standalone(_) => None,
            RedisBranch::Cluster(pool) => pool.node_for_slot(slot),
        }
    }

    #[inline]
    pub async fn acquire_for_node(&self, node_idx: usize) -> Result<RedisLease, EtpError> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.acquire().await,
            RedisBranch::Cluster(pool) => pool.acquire_for_node(node_idx).await,
        }
    }

    #[inline]
    pub async fn acquire_for_slot(&self, slot: u16) -> Result<RedisLease, EtpError> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.acquire().await,
            RedisBranch::Cluster(pool) => pool.acquire_for_slot(slot).await,
        }
    }

    #[inline]
    pub async fn acquire_for_addr(&self, host_port: &str) -> Result<RedisLease, EtpError> {
        match &self.branch {
            RedisBranch::Standalone(pool) => pool.acquire().await,
            RedisBranch::Cluster(pool) => pool.acquire_for_addr(host_port).await,
        }
    }

    #[inline]
    pub fn report_moved(&self, slot: u16, target_host_port: &str) -> Result<usize, EtpError> {
        match &self.branch {
            RedisBranch::Standalone(_) => Err(EtpError::Config(format!(
                "Redis ETP '{}' received cluster -MOVED redirect while configured with mode='standalone'; set mode='cluster' in etp.json",
                self.config.id
            ))),
            RedisBranch::Cluster(pool) => pool.report_moved(slot, target_host_port),
        }
    }
}
