use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use crate::arena::{EtpPageArena, ReadyAcquire, define_arena_lease};
use crate::config::EtpPoolSettings;
use crate::connect::{ColdConnectBlueprint, EtpStream, EtpTlsConfig, build_tls_target};
use crate::error::EtpError;

pub struct StreamPool {
    pub(crate) id: String,
    blueprint: ColdConnectBlueprint,
    pub(crate) arena: EtpPageArena<EtpStream>,
    pub(crate) semaphore: Semaphore,
    connect_timeout: Duration,
    idle_timeout_secs: u64,
}

impl fmt::Debug for StreamPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPool")
            .field("id", &self.id)
            .field("baseline_slots", &self.arena.baseline_slots)
            .field("total_slots", &self.arena.total_slots)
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
        let arena = EtpPageArena::new(pool_settings.pool_size);
        let semaphore = Semaphore::new(arena.total_slots);

        Ok(Self {
            id: id.to_string(),
            blueprint,
            arena,
            semaphore,
            connect_timeout,
            idle_timeout_secs,
        })
    }

    #[inline]
    pub async fn connect_fresh_stream(&self) -> Result<EtpStream, EtpError> {
        self.blueprint.connect_stream().await
    }

    #[inline]
    pub(crate) async fn connect_fresh(&self) -> Result<EtpStream, EtpError> {
        self.blueprint.connect_stream().await
    }

    pub async fn warm(&self) -> Result<(), EtpError> {
        let needed = self
            .arena
            .baseline_slots
            .saturating_sub(self.arena.baseline_active_count());
        if needed == 0 {
            return Ok(());
        }
        let mut permits = Vec::with_capacity(needed);
        for _ in 0..needed {
            match self.semaphore.try_acquire() {
                Ok(p) => permits.push(p),
                Err(_) => break,
            }
        }
        if permits.is_empty() {
            return Ok(());
        }
        let mut first_err: Option<EtpError> = None;
        for _ in 0..permits.len() {
            let Some(guard) = self.arena.claim_empty_slot(false) else {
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
        }
        drop(permits);
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    pub fn try_acquire(self: &Arc<Self>) -> Option<StreamLease> {
        let permit = self.semaphore.try_acquire().ok()?;
        match self.arena.try_acquire_ready_slot(self.idle_timeout_secs) {
            ReadyAcquire::Hit(slot_idx) => {
                permit.forget();
                Some(StreamLease::new(Arc::clone(self), slot_idx))
            }
            ReadyAcquire::Empty { discarded } => {
                drop(permit);
                if discarded {
                    self.trigger_replenish();
                }
                None
            }
        }
    }

    pub async fn acquire(self: &Arc<Self>) -> Result<StreamLease, EtpError> {
        let permit =
            match tokio::time::timeout(self.connect_timeout, self.semaphore.acquire()).await {
                Ok(Ok(permit)) => permit,
                _ => {
                    return Err(EtpError::PoolExhausted {
                        id: self.id.clone(),
                    });
                }
            };

        if let ReadyAcquire::Hit(slot_idx) =
            self.arena.try_acquire_ready_slot(self.idle_timeout_secs)
        {
            permit.forget();
            return Ok(StreamLease::new(Arc::clone(self), slot_idx));
        }

        let Some(guard) = self.arena.claim_empty_slot(true) else {
            return Err(EtpError::PoolExhausted {
                id: self.id.clone(),
            });
        };

        let stream = self.connect_fresh().await?;
        let slot_idx = guard.commit_leased(stream);
        permit.forget();
        Ok(StreamLease::new(Arc::clone(self), slot_idx))
    }

    pub(crate) fn trigger_replenish(self: &Arc<Self>) {
        if !self.arena.try_begin_replenish() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.arena.abort_replenish();
            return;
        };
        let weak = Arc::downgrade(self);
        handle.spawn(async move {
            loop {
                let Some(pool) = weak.upgrade() else {
                    break;
                };
                pool.arena.clear_replenish_pending();
                let deficit = pool
                    .arena
                    .baseline_slots
                    .saturating_sub(pool.arena.baseline_active_count());
                for _ in 0..deficit {
                    let Ok(permit) = pool.semaphore.try_acquire() else {
                        break;
                    };
                    let Some(guard) = pool.arena.claim_empty_slot(false) else {
                        drop(permit);
                        break;
                    };
                    match pool.connect_fresh().await {
                        Ok(stream) => {
                            guard.commit_warm(stream);
                            drop(permit);
                        }
                        Err(err) => {
                            drop(guard);
                            drop(permit);
                            tracing::warn!(id = %pool.id, error = %err, "ETP stream background replenishment failed");
                            pool.arena.abort_replenish();
                            return;
                        }
                    }
                }
                if pool.arena.try_finish_replenish() {
                    break;
                }
            }
        });
    }
}

define_arena_lease!(StreamLease, StreamPool, EtpStream, connect_fresh, |s| s
    .pool
    .id);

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

            pub async fn warm(&self) -> Result<(), EtpError> {
                self.pool.warm().await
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
