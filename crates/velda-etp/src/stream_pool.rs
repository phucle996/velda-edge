use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::arena::{EtpPageArena, ReadyAcquire, SLOTS_PER_CORE, define_arena_lease};
use crate::config::EtpPoolSettings;
use crate::connect::{ColdConnectBlueprint, EtpStream, EtpTlsConfig, build_tls_target};
use crate::error::EtpError;

pub struct StreamPool {
    pub(crate) id: String,
    blueprint: ColdConnectBlueprint,
    pub(crate) arena: EtpPageArena<EtpStream>,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for StreamPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPool")
            .field("id", &self.id)
            .field("lanes", &self.arena.lane_count())
            .field("slots_per_core", &SLOTS_PER_CORE)
            .field("prewarm_slots", &self.arena.prewarm_slots)
            .field("idle_len", &self.arena.ready_count())
            .finish()
    }
}

impl StreamPool {
    pub fn new(
        id: &str,
        host: &str,
        port: u16,
        tls: Option<&EtpTlsConfig>,
        pool_settings: &EtpPoolSettings,
    ) -> Result<Self, EtpError> {
        let tls_target = build_tls_target(id, host, tls)?;
        let connect_timeout = Duration::from_millis(pool_settings.connect_timeout_ms.max(1));
        let idle_timeout_secs = pool_settings.idle_timeout_ms.div_ceil(1000);
        let blueprint = ColdConnectBlueprint::new(id, host, port, tls_target, connect_timeout);
        let arena = EtpPageArena::new(pool_settings.prewarm);

        Ok(Self {
            id: id.to_string(),
            blueprint,
            arena,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    #[inline]
    pub async fn connect_fresh_stream(&self) -> Result<EtpStream, EtpError> {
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
            match self.connect_fresh_stream().await {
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

    pub fn try_acquire(self: &Arc<Self>) -> Option<StreamLease> {
        let (lane_idx, lane) = self.arena.current_lane();
        let permit = lane.semaphore.try_acquire().ok()?;
        match lane.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(StreamLease::new(Arc::clone(self), lane_idx, slot_idx))
            }
            ReadyAcquire::Empty => {
                drop(permit);
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<StreamLease, EtpError> {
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
            return Ok(StreamLease::new(Arc::clone(self), lane_idx, slot_idx));
        }

        let Some(guard) = lane.claim_empty_slot() else {
            return Err(EtpError::PoolExhausted {
                id: self.id.clone(),
            });
        };

        let stream = self.connect_fresh_stream().await?;
        let slot_idx = guard.commit_leased(stream);
        permit.forget();
        Ok(StreamLease::new(Arc::clone(self), lane_idx, slot_idx))
    }
}

define_arena_lease!(
    StreamLease,
    StreamPool,
    EtpStream,
    connect_fresh_stream,
    |s| s.pool.id
);

macro_rules! define_http_idp_etp {
    ($cfg:ident, $etp:ident, $kind:ident) => {
        use std::fmt;
        use std::sync::Arc;

        use serde::{Deserialize, Serialize};

        use crate::config::{
            EtpEntryConfig, EtpKind, EtpPoolSettings, extract_http_endpoint_fields,
        };
        use crate::connect::EtpTlsConfig;
        use crate::error::EtpError;
        use crate::stream_pool::{StreamLease, StreamPool};

        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        pub struct $cfg {
            pub id: String,
            pub endpoint: String,
            pub host: String,
            pub port: u16,
            pub host_header: String,
            pub bearer_token: Option<String>,
            pub client_id: Option<String>,
            pub client_secret: Option<String>,
            pub custom_headers: Vec<(String, String)>,
            pub pool: EtpPoolSettings,
            pub tls: Option<EtpTlsConfig>,
        }

        impl $cfg {
            pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
                let f = extract_http_endpoint_fields(entry, EtpKind::$kind)?;
                Ok(Self {
                    id: entry.id.clone(),
                    endpoint: f.endpoint,
                    host: f.host,
                    port: f.port,
                    host_header: f.host_header,
                    bearer_token: f.bearer_token,
                    client_id: f.client_id,
                    client_secret: f.client_secret,
                    custom_headers: f.custom_headers,
                    pool: entry.pool.clone(),
                    tls: f.tls,
                })
            }
        }

        pub struct $etp {
            pub config: $cfg,
            pub pool: Arc<StreamPool>,
        }

        impl fmt::Debug for $etp {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($etp))
                    .field("id", &self.config.id)
                    .field("endpoint", &self.config.endpoint)
                    .finish()
            }
        }

        impl $etp {
            pub fn from_entry(entry: &EtpEntryConfig) -> Result<Self, EtpError> {
                let cfg = $cfg::from_entry(entry)?;
                let pool = Arc::new(StreamPool::new(
                    &cfg.id,
                    &cfg.host,
                    cfg.port,
                    cfg.tls.as_ref(),
                    &cfg.pool,
                )?);
                Ok(Self { config: cfg, pool })
            }

            pub async fn warm_lane(&self, lane: usize) -> Result<(), EtpError> {
                self.pool.warm_lane(lane).await
            }

            #[inline]
            pub fn reclaim_lane(&self, lane: usize) -> usize {
                self.pool.reclaim_lane(lane)
            }

            #[inline]
            pub fn try_acquire(&self) -> Option<StreamLease> {
                self.pool.try_acquire()
            }

            #[inline]
            pub async fn acquire(&self) -> Result<StreamLease, EtpError> {
                self.pool.acquire().await
            }
        }
    };
}

pub(crate) use define_http_idp_etp;
