use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::arena::{EtpPageArena, ReadyAcquire, SLOTS_PER_CORE};
use crate::clickhouse::config::ClickHouseEtpConfig;
use crate::clickhouse::lease::ClickHouseLease;
use crate::config::EtpEntryConfig;
use crate::connect::{ColdConnectBlueprint, EtpStream, build_tls_target};
use crate::error::EtpError;

pub struct ClickHouseEtp {
    pub config: ClickHouseEtpConfig,
    blueprint: ColdConnectBlueprint,
    pub(crate) arena: EtpPageArena<EtpStream>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for ClickHouseEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClickHouseEtp")
            .field("id", &self.config.id)
            .field("host", &self.config.host)
            .field("port", &self.config.port)
            .field("database", &self.config.database)
            .field("lanes", &self.arena.lane_count())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.arena.prewarm_slots)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl ClickHouseEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = ClickHouseEtpConfig::from_entry(entry)?;
        Self::new(config)
    }

    pub fn new(config: ClickHouseEtpConfig) -> Result<Self, EtpError> {
        let tls_target = build_tls_target(&config.id, &config.host, config.tls.as_ref())?;
        let connect_timeout = Duration::from_millis(config.pool.connect_timeout_ms.max(1));
        let idle_timeout_secs = config.pool.idle_timeout_ms.div_ceil(1000);

        let blueprint = ColdConnectBlueprint::new(
            &config.id,
            &config.host,
            config.port,
            tls_target,
            connect_timeout,
        );

        let arena = EtpPageArena::new(config.pool.prewarm);

        Ok(Self {
            config,
            blueprint,
            arena,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    pub(crate) async fn connect_fresh(&self) -> Result<EtpStream, EtpError> {
        self.blueprint.connect_stream().await
    }

    pub async fn warm_lane(&self, lane_idx: usize) -> Result<(), EtpError> {
        let needed = self.arena.prewarm_deficit_lane(lane_idx);
        if needed == 0 {
            return Ok(());
        }
        let lane = self.arena.lane(lane_idx);
        let mut first_err: Option<EtpError> = None;
        for _ in 0..needed {
            let Ok(permit) = lane.semaphore.try_acquire() else {
                break;
            };
            let Some(guard) = lane.claim_empty_slot() else {
                drop(permit);
                break;
            };
            match self.connect_fresh().await {
                Ok(stream) => guard.commit_warm(stream),
                Err(err) => {
                    drop(guard);
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
            drop(permit);
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    #[inline]
    pub fn reclaim_lane(&self, lane_idx: usize) -> usize {
        self.arena.reclaim_lane(lane_idx, self.idle_timeout_secs)
    }

    pub fn try_acquire(self: &Arc<Self>) -> Option<ClickHouseLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(ClickHouseLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<ClickHouseLease, EtpError> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit =
            match tokio::time::timeout(self.connect_timeout, lane.semaphore.acquire()).await {
                Ok(Ok(permit)) => permit,
                _ => {
                    return Err(EtpError::PoolExhausted {
                        id: self.config.id.clone(),
                    });
                }
            };

        if let ReadyAcquire::Hit(slot_idx) = lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            permit.forget();
            return Ok(ClickHouseLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.config.id.clone(),
            });
        };

        let stream = self.connect_fresh().await?;
        let slot_idx = guard.commit_leased(stream);
        permit.forget();
        Ok(ClickHouseLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}
