use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UdpSocket;

use crate::arena::{EtpPageArena, ReadyAcquire, SLOTS_PER_CORE};
use crate::config::EtpEntryConfig;
use crate::connect::{ColdTargetAddr, ip_u128_to_socket_addr};
use crate::error::EtpError;
use crate::statsd::config::StatsdEtpConfig;
use crate::statsd::lease::StatsdLease;

pub struct StatsdEtp {
    pub config: StatsdEtpConfig,
    target: ColdTargetAddr,
    pub(crate) arena: EtpPageArena<UdpSocket>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for StatsdEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatsdEtp")
            .field("id", &self.config.id)
            .field("endpoint", &self.config.endpoint)
            .field("flavor", &self.config.flavor)
            .field("lanes", &self.arena.lane_count())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.arena.prewarm_slots)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl StatsdEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        Self::new(StatsdEtpConfig::from_entry(entry)?)
    }

    pub fn new(config: StatsdEtpConfig) -> Result<Self, EtpError> {
        let target = ColdTargetAddr::parse(&config.host, config.port);
        let arena = EtpPageArena::new(config.pool.prewarm);
        let connect_timeout = Duration::from_millis(config.pool.connect_timeout_ms.max(1));
        let idle_timeout_secs = config.pool.idle_timeout_ms.div_ceil(1000);

        Ok(Self {
            config,
            target,
            arena,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    pub(crate) async fn connect_fresh(&self) -> Result<UdpSocket, EtpError> {
        let target_addr: SocketAddr = match &self.target {
            ColdTargetAddr::Ip { addr, .. } => *addr,
            ColdTargetAddr::Dns {
                host,
                port,
                port_be,
                ..
            } => {
                let cached = self.target.cached_ip_u128();
                if cached != 0 {
                    ip_u128_to_socket_addr(cached, *port_be)
                } else {
                    let resolved = tokio::net::lookup_host((&**host, *port))
                        .await?
                        .next()
                        .ok_or_else(|| {
                            EtpError::Config(format!(
                                "StatsD ETP '{}' host '{host}:{port}' resolved no addresses",
                                self.config.id
                            ))
                        })?;
                    self.target.freeze_ip(resolved.ip());
                    resolved
                }
            }
        };

        let bind_addr = match target_addr {
            SocketAddr::V4(_) => "0.0.0.0:0",
            SocketAddr::V6(_) => "[::]:0",
        };
        let socket = UdpSocket::bind(bind_addr).await?;
        socket.connect(target_addr).await?;
        Ok(socket)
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
                Ok(socket) => guard.commit_warm(socket),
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

    pub fn try_acquire(self: &Arc<Self>) -> Option<StatsdLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(StatsdLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<StatsdLease, EtpError> {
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
            return Ok(StatsdLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.config.id.clone(),
            });
        };

        let socket = self.connect_fresh().await?;
        let slot_idx = guard.commit_leased(socket);
        permit.forget();
        Ok(StatsdLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}
