use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::arena::{EtpPageArena, ReadyAcquire};
use crate::config::EtpEntryConfig;
use crate::connect::{ColdConnectBlueprint, EtpStream, build_tls_target, read_crlf_line};
use crate::dragonfly::config::DragonflyEtpConfig;
use crate::dragonfly::lease::DragonflyLease;
use crate::error::EtpError;
use crate::redis::cluster::slots::{encode_resp_auth, encode_resp_select};

pub struct DragonflyEtp {
    pub config: DragonflyEtpConfig,
    blueprint: ColdConnectBlueprint,
    prebaked_handshake: Option<Box<[u8]>>,
    handshake_replies: u8,
    pub(crate) arena: EtpPageArena<EtpStream>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for DragonflyEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DragonflyEtp")
            .field("id", &self.config.id)
            .field("host", &self.config.host)
            .field("port", &self.config.port)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl DragonflyEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        let config = DragonflyEtpConfig::from_entry(entry)?;
        Self::new(config)
    }

    pub fn new(config: DragonflyEtpConfig) -> Result<Self, EtpError> {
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

        let mut handshake = Vec::new();
        let mut handshake_replies: u8 = 0;
        if let Some(pw) = &config.password {
            handshake.extend_from_slice(&encode_resp_auth(config.username.as_deref(), pw));
            handshake_replies += 1;
        }
        if config.db > 0 {
            handshake.extend_from_slice(&encode_resp_select(config.db));
            handshake_replies += 1;
        }
        let prebaked_handshake = if handshake.is_empty() {
            None
        } else {
            Some(handshake.into_boxed_slice())
        };

        let arena = EtpPageArena::new(config.pool.prewarm);

        Ok(Self {
            config,
            blueprint,
            prebaked_handshake,
            handshake_replies,
            arena,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    pub async fn connect_authenticated(&self) -> Result<EtpStream, EtpError> {
        let mut stream = self.blueprint.connect_stream().await?;
        let Some(ref frame) = self.prebaked_handshake else {
            return Ok(stream);
        };

        let handshake = async {
            stream.write_all(frame).await?;
            stream.flush().await?;
            for step in 0..self.handshake_replies {
                let reply = read_crlf_line(&mut stream, 16 * 1024, "Dragonfly").await?;
                if !reply.starts_with("+OK") {
                    return Err(EtpError::Config(format!(
                        "Dragonfly '{}' handshake step {step} failed: {reply}",
                        self.config.id
                    )));
                }
            }
            Ok(stream)
        };

        let timeout_ms = u64::try_from(self.connect_timeout.as_millis()).unwrap_or(u64::MAX);
        tokio::time::timeout(self.connect_timeout, handshake)
            .await
            .map_err(|_| EtpError::Timeout {
                id: self.config.id.clone(),
                timeout_ms,
            })?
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
            match self.connect_authenticated().await {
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

    pub fn try_acquire(self: &Arc<Self>) -> Option<DragonflyLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(DragonflyLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<DragonflyLease, EtpError> {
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
            return Ok(DragonflyLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.config.id.clone(),
            });
        };

        let stream = self.connect_authenticated().await?;
        let slot_idx = guard.commit_leased(stream);
        permit.forget();
        Ok(DragonflyLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}
