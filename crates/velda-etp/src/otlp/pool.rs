use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::arena::{ArenaSlot, EtpPageArena, ReadyAcquire, SLOTS_PER_CORE};
use crate::config::EtpEntryConfig;
use crate::connect::{
    ColdConnectBlueprint, EtpStream, build_tls_target, build_tls_target_with_alpn,
};
use crate::error::EtpError;
use crate::otlp::config::{OtlpEtpConfig, OtlpProtocol};
use crate::otlp::lease::OtlpLease;

pub enum OtlpConn {
    Http(EtpStream),
    Grpc(h2::client::SendRequest<bytes::Bytes>),
}

const _: () = assert!(std::mem::size_of::<ArenaSlot<OtlpConn>>() == 64);

pub struct OtlpEtp {
    pub config: OtlpEtpConfig,
    blueprint: ColdConnectBlueprint,
    pub(crate) arena: EtpPageArena<OtlpConn>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for OtlpEtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtlpEtp")
            .field("id", &self.config.id)
            .field("endpoint", &self.config.endpoint)
            .field("protocol", &self.config.protocol)
            .field("lanes", &self.arena.lane_count())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.arena.prewarm_slots)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl OtlpEtp {
    pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
        Self::new(OtlpEtpConfig::from_entry(entry)?)
    }

    pub fn new(config: OtlpEtpConfig) -> Result<Self, EtpError> {
        let tls_target = match config.protocol {
            OtlpProtocol::HttpProtobuf | OtlpProtocol::HttpJson => {
                build_tls_target(&config.id, &config.host, config.tls.as_ref())?
            }
            OtlpProtocol::Grpc => {
                build_tls_target_with_alpn(&config.id, &config.host, config.tls.as_ref(), &[b"h2"])?
            }
        };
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

    pub(crate) async fn connect_fresh(&self) -> Result<OtlpConn, EtpError> {
        let stream = self.blueprint.connect_stream().await?;
        match self.config.protocol {
            OtlpProtocol::HttpProtobuf | OtlpProtocol::HttpJson => Ok(OtlpConn::Http(stream)),
            OtlpProtocol::Grpc => {
                let (send_request, connection) =
                    match tokio::time::timeout(self.connect_timeout, h2::client::handshake(stream))
                        .await
                    {
                        Ok(Ok(pair)) => pair,
                        Ok(Err(e)) => {
                            return Err(EtpError::Tls(format!(
                                "OTLP ETP '{}' HTTP/2 handshake failed: {e}",
                                self.config.id
                            )));
                        }
                        Err(_) => {
                            return Err(EtpError::Timeout {
                                id: self.config.id.clone(),
                                timeout_ms: u64::try_from(self.connect_timeout.as_millis())
                                    .unwrap_or(u64::MAX),
                            });
                        }
                    };

                tokio::spawn(async move {
                    if let Err(err) = connection.await {
                        tracing::debug!(error = %err, "OTLP H2 connection driver terminated");
                    }
                });

                let ready_req = send_request.ready().await.map_err(|e| {
                    EtpError::Io(std::io::Error::other(format!(
                        "OTLP ETP '{}' HTTP/2 client not ready: {e}",
                        self.config.id
                    )))
                })?;

                Ok(OtlpConn::Grpc(ready_req))
            }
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
            match self.connect_fresh().await {
                Ok(conn) => guard.commit_warm(conn),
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

    pub fn try_acquire(self: &Arc<Self>) -> Option<OtlpLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(OtlpLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<OtlpLease, EtpError> {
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
            return Ok(OtlpLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.config.id.clone(),
            });
        };

        let conn = self.connect_fresh().await?;
        let slot_idx = guard.commit_leased(conn);
        permit.forget();
        Ok(OtlpLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}
