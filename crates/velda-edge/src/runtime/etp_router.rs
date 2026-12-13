use std::sync::Arc;

use rustc_hash::FxHashMap;
use velda_etp::{EtpInstance, EtpRegistry};
use velda_sync::domain::etp::EtpSyncConfig;
use velda_sync::domain::route::RouteConfig;

use crate::error::EdgeError;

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
        Ok(Self { routes: table })
    }

    pub fn authenticate(
        &self,
        listener_hash: u32,
        conn_key: &str,
        ts_le: &[u8; 8],
        payload: &[u8],
        sig: &[u8; 32],
    ) -> Option<&EtpRouteTarget> {
        let target = self.routes.get(&(listener_hash, conn_key.to_string()))?;
        if velda_seal::verify_vetp_hmac(&target.secret, conn_key.as_bytes(), ts_le, payload, sig) {
            Some(target)
        } else {
            None
        }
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
