use std::time::Duration;

use crate::error::RouterError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpRoute {
    pub id: u16,
    pub listener_id: u32,
    pub upstream_id: u16,
    pub udp_idle_timeout: Option<Duration>,
    pub session_affinity: UdpSessionAffinity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UdpSessionAffinity {
    #[default]
    ClientAddr,
    PayloadToken {
        offset: u16,
        len: u8,
    },
}

impl UdpSessionAffinity {
    #[inline]
    pub fn extract_token(&self, payload: &[u8]) -> Option<u64> {
        let Self::PayloadToken { offset, len } = *self else {
            return None;
        };
        if len == 0 || len > 16 {
            return None;
        }
        let start = offset as usize;
        let end = start.checked_add(len as usize)?;
        if payload.len() < end {
            return None;
        }

        let slice = &payload[start..end];
        match slice.len() {
            8 => Some(u64::from_le_bytes(slice.try_into().ok()?)),
            4 => Some(u32::from_le_bytes(slice.try_into().ok()?) as u64),
            1..=7 => {
                let mut buf = [0u8; 8];
                buf[..slice.len()].copy_from_slice(slice);
                Some(u64::from_le_bytes(buf))
            }
            9..=16 => {
                let mut hash: u64 = 0xcbf29ce484222325;
                for &byte in slice {
                    hash = (hash ^ (byte as u64)).wrapping_mul(0x100000001b3);
                }
                Some(hash)
            }
            _ => None,
        }
    }
}

impl UdpRoute {
    #[inline]
    pub const fn new(id: u16, listener_id: u32, upstream_id: u16) -> Self {
        Self {
            id,
            listener_id,
            upstream_id,
            udp_idle_timeout: None,
            session_affinity: UdpSessionAffinity::ClientAddr,
        }
    }

    #[inline]
    pub const fn with_udp_idle_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.udp_idle_timeout = timeout;
        self
    }

    #[inline]
    pub const fn with_session_affinity(mut self, affinity: UdpSessionAffinity) -> Self {
        self.session_affinity = affinity;
        self
    }

    #[inline]
    pub const fn is_unidirectional(&self) -> bool {
        self.udp_idle_timeout.is_none()
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UdpRouter {
    routes: Vec<UdpRoute>,
}

impl UdpRouter {
    pub fn new(routes: impl IntoIterator<Item = UdpRoute>) -> Result<Self, RouterError> {
        let mut vec: Vec<UdpRoute> = routes.into_iter().collect();
        vec.sort_by_key(|r| r.listener_id);
        for w in vec.windows(2) {
            if w[0].listener_id == w[1].listener_id {
                return Err(RouterError::DuplicateRoute {
                    listener: w[0].listener_id.to_string(),
                    protocol: "Udp".to_string(),
                });
            }
        }
        Ok(Self { routes: vec })
    }

    #[inline]
    pub fn route(&self, listener_id: u32) -> Option<&UdpRoute> {
        if self.routes.len() <= 16 {
            self.routes.iter().find(|r| r.listener_id == listener_id)
        } else {
            self.routes
                .binary_search_by_key(&listener_id, |r| r.listener_id)
                .ok()
                .map(|idx| &self.routes[idx])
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

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::fnv1a_hash_32;

    #[test]
    fn lookup() {
        let l1 = fnv1a_hash_32("dns-in");
        let l2 = fnv1a_hash_32("syslog-in");
        let router = UdpRouter::new([
            UdpRoute::new(1, l1, 10).with_udp_idle_timeout(Some(Duration::from_secs(30))),
            UdpRoute::new(2, l2, 20),
        ])
        .unwrap();
        assert_eq!(router.len(), 2);
        assert!(!router.is_empty());

        let r1 = router.route(l1).unwrap();
        assert_eq!((r1.id, r1.upstream_id), (1, 10));
        assert!(!r1.is_unidirectional());

        let r2 = router.route(l2).unwrap();
        assert_eq!((r2.id, r2.upstream_id), (2, 20));
        assert!(r2.is_unidirectional());

        assert!(router.route(fnv1a_hash_32("unknown")).is_none());
    }

    #[test]
    fn duplicate_listener() {
        let l1 = fnv1a_hash_32("dns");
        let err = UdpRouter::new([UdpRoute::new(1, l1, 10), UdpRoute::new(2, l1, 20)]).unwrap_err();
        assert!(matches!(err, RouterError::DuplicateRoute { .. }));
    }
}
