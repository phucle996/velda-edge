use std::sync::{Arc, Mutex};

use rustc_hash::FxHashMap;
use velda_etp::{EtpInstance, EtpRegistry};
use velda_sync::domain::etp::EtpSyncConfig;
use velda_sync::domain::route::RouteConfig;

use crate::error::EdgeError;

const VETP_REPLAY_MAX_ENTRIES: usize = 16_384;
const VETP_REPLAY_WINDOW_SECS: i64 = 125;
const DUMMY_VETP_SECRET: [u8; 32] = [0xA5; 32];

pub struct EtpRouteTarget {
    pub route_id: u16,
    pub target_id: u16,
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
            .field("route_id", &self.route_id)
            .field("target_id", &self.target_id)
            .field("etp_id", &self.etp_id)
            .finish_non_exhaustive()
    }
}

/// Isolated L4 ETP routing table built exclusively from explicit Route -> ETP bindings.
/// Internal container/plugin ETPs without an explicit route are never exposed here.
#[derive(Debug, Default)]
pub struct EtpRouter {
    routes: FxHashMap<(u32, String), EtpRouteTarget>,
    replay_seen: Mutex<FxHashMap<[u8; 32], i64>>,
}

impl EtpRouter {
    pub fn build(
        routes: &[RouteConfig],
        etps: &[EtpSyncConfig],
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Self, EdgeError> {
        let mut table = FxHashMap::default();
        for (idx, route) in routes.iter().enumerate() {
            if route.etp.is_empty() {
                continue;
            }
            let Some(etp_idx) = etps.iter().position(|e| e.id == route.etp) else {
                return Err(EdgeError::InvalidConfig {
                    detail: format!(
                        "ETP route '{}' references unknown ETP '{}'",
                        route.id, route.etp
                    ),
                });
            };
            let etp_cfg = &etps[etp_idx];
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
            table.insert(
                (listener_hash, conn_key.to_string()),
                EtpRouteTarget {
                    route_id: idx as u16,
                    target_id: velda_core::etp_target_id(etp_idx as u16),
                    etp_id: etp_cfg.id.trim().to_string(),
                    instance,
                    secret,
                },
            );
        }
        Ok(Self {
            routes: table,
            replay_seen: Mutex::new(FxHashMap::default()),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn authenticate(
        &self,
        listener_hash: u32,
        version: u8,
        flags_le: &[u8; 2],
        conn_key: &str,
        ts_le: &[u8; 8],
        now_secs: i64,
        payload: &[u8],
        sig: &[u8; 32],
    ) -> Option<&EtpRouteTarget> {
        let Some(target) = self.routes.get(&(listener_hash, conn_key.to_string())) else {
            let _ = velda_seal::verify_vetp_hmac(
                &DUMMY_VETP_SECRET,
                version,
                flags_le,
                conn_key.as_bytes(),
                ts_le,
                payload,
                sig,
            );
            return None;
        };
        if !velda_seal::verify_vetp_hmac(
            &target.secret,
            version,
            flags_le,
            conn_key.as_bytes(),
            ts_le,
            payload,
            sig,
        ) {
            return None;
        }
        let mut seen = self.replay_seen.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= VETP_REPLAY_MAX_ENTRIES {
            let cutoff = now_secs - VETP_REPLAY_WINDOW_SECS;
            seen.retain(|_, &mut t| t >= cutoff);
            if seen.len() >= VETP_REPLAY_MAX_ENTRIES {
                seen.clear();
            }
        }
        if let Some(&prev_ts) = seen.get(sig)
            && now_secs - prev_ts <= VETP_REPLAY_WINDOW_SECS
        {
            return None;
        }
        seen.insert(*sig, now_secs);
        Some(target)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.routes.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }
}
