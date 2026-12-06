use crate::error::RouterError;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpRoute {
    pub id: u16,
    pub upstream_id: u16,
    pub listener_id: u32,
}

impl TcpRoute {
    #[inline]
    pub const fn new(id: u16, listener_id: u32, upstream_id: u16) -> Self {
        Self {
            id,
            upstream_id,
            listener_id,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TcpRouter {
    routes: Vec<TcpRoute>,
}

impl TcpRouter {
    pub fn new(routes: impl IntoIterator<Item = TcpRoute>) -> Result<Self, RouterError> {
        let mut vec: Vec<TcpRoute> = routes.into_iter().collect();
        vec.sort_by_key(|r| r.listener_id);
        for w in vec.windows(2) {
            if w[0].listener_id == w[1].listener_id {
                return Err(RouterError::DuplicateRoute {
                    listener: w[0].listener_id.to_string(),
                    protocol: "Tcp".to_string(),
                });
            }
        }
        Ok(Self { routes: vec })
    }

    #[inline]
    pub fn route(&self, listener_id: u32) -> Option<&TcpRoute> {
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
        let l1 = fnv1a_hash_32("postgres-in");
        let l2 = fnv1a_hash_32("redis-in");
        let router = TcpRouter::new([TcpRoute::new(1, l1, 10), TcpRoute::new(2, l2, 20)]).unwrap();
        assert_eq!(router.len(), 2);
        assert!(!router.is_empty());

        let r1 = router.route(l1).unwrap();
        assert_eq!((r1.id, r1.upstream_id), (1, 10));
        let r2 = router.route(l2).unwrap();
        assert_eq!((r2.id, r2.upstream_id), (2, 20));
        assert!(router.route(fnv1a_hash_32("unknown")).is_none());
    }

    #[test]
    fn duplicate_listener() {
        let l1 = fnv1a_hash_32("redis");
        let err = TcpRouter::new([TcpRoute::new(1, l1, 10), TcpRoute::new(2, l1, 20)]).unwrap_err();
        assert!(matches!(err, RouterError::DuplicateRoute { .. }));
    }
}
