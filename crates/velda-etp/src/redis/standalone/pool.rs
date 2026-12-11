use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::arena::{EtpPageArena, ReadyAcquire, SLOTS_PER_CORE};
use crate::config::EtpPoolSettings;
use crate::connect::{
    ColdConnectBlueprint, EtpStream, EtpTlsConfig, build_tls_target, read_crlf_line,
};
use crate::error::EtpError;
use crate::redis::cluster::slots::{encode_resp_auth, encode_resp_select};
use crate::redis::config::RedisEtpConfig;
use crate::redis::lease::RedisLease;

pub struct RedisStandalonePool {
    pub id: String,
    host: String,
    port: u16,
    db: u16,
    blueprint: ColdConnectBlueprint,
    prebaked_handshake: Option<Box<[u8]>>,
    handshake_replies: u8,
    pub(crate) arena: EtpPageArena<EtpStream>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for RedisStandalonePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisStandalonePool")
            .field("id", &self.id)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("db", &self.db)
            .field("lanes", &self.arena.lane_count())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.arena.prewarm_slots)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl RedisStandalonePool {
    pub fn from_config(config: &RedisEtpConfig) -> Result<Self, EtpError> {
        Self::from_endpoint(
            &config.id,
            &config.host,
            config.port,
            config.username.as_deref(),
            config.password.as_deref(),
            config.db,
            &config.pool,
            config.tls.as_ref(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_endpoint(
        id: &str,
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        db: u16,
        pool_settings: &EtpPoolSettings,
        tls: Option<&EtpTlsConfig>,
    ) -> Result<Self, EtpError> {
        let tls_target = build_tls_target(id, host, tls)?;
        let connect_timeout = Duration::from_millis(pool_settings.connect_timeout_ms.max(1));
        let idle_timeout_secs = pool_settings.idle_timeout_ms.div_ceil(1000);

        let blueprint = ColdConnectBlueprint::new(id, host, port, tls_target, connect_timeout);

        let mut handshake = Vec::new();
        let mut handshake_replies: u8 = 0;
        if let Some(pw) = password {
            handshake.extend_from_slice(&encode_resp_auth(username, pw));
            handshake_replies += 1;
        }
        if db > 0 {
            handshake.extend_from_slice(&encode_resp_select(db));
            handshake_replies += 1;
        }
        let prebaked_handshake = if handshake.is_empty() {
            None
        } else {
            Some(handshake.into_boxed_slice())
        };

        let arena = EtpPageArena::new(pool_settings.prewarm);

        Ok(Self {
            id: id.to_string(),
            host: host.to_string(),
            port,
            db,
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
                let reply = read_crlf_line(&mut stream, 16 * 1024, "Redis").await?;
                if !reply.starts_with("+OK") {
                    return Err(EtpError::Config(format!(
                        "Redis '{}' handshake step {step} failed: {reply}",
                        self.id
                    )));
                }
            }
            Ok(stream)
        };

        let timeout_ms = u64::try_from(self.connect_timeout.as_millis()).unwrap_or(u64::MAX);
        match tokio::time::timeout(self.connect_timeout, handshake).await {
            Ok(res) => res,
            Err(_) => Err(EtpError::Timeout {
                id: self.id.clone(),
                timeout_ms,
            }),
        }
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

    pub fn try_acquire(self: &Arc<Self>) -> Option<RedisLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(RedisLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<RedisLease, EtpError> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit =
            match tokio::time::timeout(self.connect_timeout, lane.semaphore.acquire()).await {
                Ok(Ok(permit)) => permit,
                _ => {
                    return Err(EtpError::PoolExhausted {
                        id: self.id.clone(),
                    });
                }
            };

        if let ReadyAcquire::Hit(slot_idx) = lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            permit.forget();
            return Ok(RedisLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.id.clone(),
            });
        };

        let stream = self.connect_authenticated().await?;
        let slot_idx = guard.commit_leased(stream);
        permit.forget();
        Ok(RedisLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}
