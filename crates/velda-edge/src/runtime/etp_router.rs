use std::sync::{Arc, Mutex};

use rustc_hash::FxHashMap;
use velda_etp::{EtpInstance, EtpRegistry};
use velda_sync::domain::etp::EtpSyncConfig;
use velda_sync::domain::route::RouteConfig;

use crate::error::EdgeError;

const VETP_REPLAY_SHARDS: usize = 16;
const VETP_REPLAY_MAX_PER_SHARD: usize = 1_024;
const VETP_REPLAY_WINDOW_SECS: i64 = 125;
const DUMMY_VETP_SECRET: [u8; 32] = [0xA5; 32];

pub struct EtpRouteTarget {
    pub etp_id: String,
    pub instance: Arc<EtpInstance>,
    secret: Vec<u8>,
}

impl Drop for EtpRouteTarget {
    fn drop(&mut self) {
        velda_seal::wipe_bytes(&mut self.secret);
    }
}

impl std::fmt::Debug for EtpRouteTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EtpRouteTarget")
            .field("etp_id", &self.etp_id)
            .finish_non_exhaustive()
    }
}

pub struct VetpAuthFrame<'a> {
    pub version: u8,
    pub flags_le: &'a [u8; 2],
    pub conn_key: &'a str,
    pub ts_le: &'a [u8; 8],
    pub payload: &'a [u8],
    pub sig: &'a [u8; 32],
}

#[derive(Debug, Default)]
pub struct EtpRouter {
    routes: FxHashMap<u32, FxHashMap<Box<str>, EtpRouteTarget>>,
    replay_shards: [Mutex<FxHashMap<[u8; 32], i64>>; VETP_REPLAY_SHARDS],
}

impl EtpRouter {
    pub fn build(
        routes: &[RouteConfig],
        etps: &[EtpSyncConfig],
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Self, EdgeError> {
        let mut table: FxHashMap<u32, FxHashMap<Box<str>, EtpRouteTarget>> = FxHashMap::default();
        for route in routes {
            if route.etp.is_empty() {
                continue;
            }
            let Some(etp_cfg) = etps.iter().find(|e| e.id == route.etp) else {
                return Err(EdgeError::InvalidConfig {
                    detail: format!(
                        "ETP route '{}' references unknown ETP '{}'",
                        route.id, route.etp
                    ),
                });
            };
            let conn_key = etp_cfg.connection_key.trim();
            if conn_key.is_empty() || etp_cfg.connection_secret.trim().is_empty() {
                tracing::warn!(
                    route = %route.id,
                    etp = %route.etp,
                    "Skipping ETP route without sealed connection credentials"
                );
                continue;
            }
            let Some(mut plain_secret) =
                etp_cfg.unseal_connection_secret(keyring).map_err(|e| {
                    EdgeError::InvalidConfig {
                        detail: e.to_string(),
                    }
                })?
            else {
                continue;
            };
            let secret = plain_secret.as_bytes().to_vec();
            // SAFETY: zeroize temporary secret String bytes before freeing.
            unsafe { velda_seal::wipe_bytes(plain_secret.as_bytes_mut()) };

            let Some(instance) = etp_registry.entries.get(etp_cfg.id.trim()).cloned() else {
                return Err(EdgeError::InvalidConfig {
                    detail: format!(
                        "ETP route '{}' references uninitialized ETP '{}'",
                        route.id, route.etp
                    ),
                });
            };
            let listener_hash = route.listener_id();
            table.entry(listener_hash).or_default().insert(
                conn_key.into(),
                EtpRouteTarget {
                    etp_id: etp_cfg.id.trim().to_string(),
                    instance,
                    secret,
                },
            );
        }
        Ok(Self {
            routes: table,
            replay_shards: std::array::from_fn(|_| Mutex::new(FxHashMap::default())),
        })
    }

    pub fn authenticate(
        &self,
        listener_hash: u32,
        frame: &VetpAuthFrame<'_>,
        now_secs: i64,
    ) -> Option<&EtpRouteTarget> {
        let Some(target) = self
            .routes
            .get(&listener_hash)
            .and_then(|by_key| by_key.get(frame.conn_key))
        else {
            let _ = velda_seal::verify_vetp_hmac(
                &DUMMY_VETP_SECRET,
                frame.version,
                frame.flags_le,
                frame.conn_key.as_bytes(),
                frame.ts_le,
                frame.payload,
                frame.sig,
            );
            return None;
        };
        if !velda_seal::verify_vetp_hmac(
            &target.secret,
            frame.version,
            frame.flags_le,
            frame.conn_key.as_bytes(),
            frame.ts_le,
            frame.payload,
            frame.sig,
        ) {
            return None;
        }
        let shard = &self.replay_shards[(frame.sig[0] as usize) & (VETP_REPLAY_SHARDS - 1)];
        let mut seen = shard.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= VETP_REPLAY_MAX_PER_SHARD {
            let cutoff = now_secs - VETP_REPLAY_WINDOW_SECS;
            seen.retain(|_, &mut t| t >= cutoff);
            if seen.len() >= VETP_REPLAY_MAX_PER_SHARD {
                seen.clear();
            }
        }
        if let Some(&prev_ts) = seen.get(frame.sig)
            && now_secs - prev_ts <= VETP_REPLAY_WINDOW_SECS
        {
            return None;
        }
        seen.insert(*frame.sig, now_secs);
        Some(target)
    }
}
