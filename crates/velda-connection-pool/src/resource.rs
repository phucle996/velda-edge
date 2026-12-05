use std::fmt;
use std::time::Instant;

pub trait PoolableResource: Send + Sync + fmt::Debug + 'static {
    fn is_healthy(&self) -> bool;

    fn close(&mut self);

    #[inline]
    fn created_at(&self) -> Instant {
        Instant::now()
    }

    #[inline]
    fn last_used_at(&self) -> Instant {
        Instant::now()
    }

    #[inline]
    fn touch(&mut self) {}

    #[inline]
    fn touch_at(&mut self, _now: Instant) {}

    #[inline]
    fn on_cold_store(&mut self) {}

    #[inline]
    fn on_hot_restore(&mut self) {}
}

impl<T: PoolableResource + ?Sized> PoolableResource for Box<T> {
    #[inline]
    fn is_healthy(&self) -> bool {
        (**self).is_healthy()
    }

    #[inline]
    fn created_at(&self) -> Instant {
        (**self).created_at()
    }

    #[inline]
    fn last_used_at(&self) -> Instant {
        (**self).last_used_at()
    }

    #[inline]
    fn touch(&mut self) {
        (**self).touch();
    }

    #[inline]
    fn on_cold_store(&mut self) {
        (**self).on_cold_store();
    }

    #[inline]
    fn on_hot_restore(&mut self) {
        (**self).on_hot_restore();
    }

    #[inline]
    fn touch_at(&mut self, now: Instant) {
        (**self).touch_at(now);
    }

    #[inline]
    fn close(&mut self) {
        (**self).close();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::lease::SequentialLease;
    use crate::pool::PoolManager;

    #[derive(Debug)]
    struct MockResource {
        healthy: AtomicBool,
        created_at: Instant,
        last_used_at: Instant,
        closed: AtomicBool,
    }

    impl MockResource {
        fn new() -> Self {
            Self {
                healthy: AtomicBool::new(true),
                created_at: Instant::now(),
                last_used_at: Instant::now(),
                closed: AtomicBool::new(false),
            }
        }
    }

    impl PoolableResource for MockResource {
        fn is_healthy(&self) -> bool {
            self.healthy.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire)
        }

        fn created_at(&self) -> Instant {
            self.created_at
        }

        fn last_used_at(&self) -> Instant {
            self.last_used_at
        }

        fn touch(&mut self) {
            self.last_used_at = Instant::now();
        }

        fn close(&mut self) {
            self.healthy.store(false, Ordering::Release);
            self.closed.store(true, Ordering::Release);
        }
    }

    #[test]
    fn boxed_resource() {
        let mut boxed: Box<dyn PoolableResource> = Box::new(MockResource::new());
        assert!(boxed.is_healthy());
        assert!(boxed.created_at() <= Instant::now());
        boxed.touch();
        boxed.close();
        assert!(!boxed.is_healthy());
    }

    #[test]
    fn lease_lifecycle() {
        let pool = Arc::new(PoolManager::<String, MockResource>::new());
        let key = "backend".to_string();

        let mut lease =
            SequentialLease::new(MockResource::new(), key.clone(), Arc::clone(&pool), false);
        assert_eq!(&lease.key, &key);
        assert!(!lease.is_draining);
        assert!(lease.is_healthy());
        let before = lease.last_used_at();
        std::thread::sleep(Duration::from_millis(1));
        lease.touch();
        assert!(lease.last_used_at() > before);
        assert!(lease.into_inner().is_some());
        assert_eq!(pool.total_idle_conns(), 0);

        SequentialLease::new(MockResource::new(), key.clone(), Arc::clone(&pool), false)
            .release(true);
        assert_eq!(pool.total_idle_conns(), 1);
        pool.acquire_lease(&key, Duration::from_secs(30))
            .unwrap()
            .release(false);
        assert_eq!(pool.total_idle_conns(), 0);

        {
            let mut unhealthy =
                SequentialLease::new(MockResource::new(), key.clone(), Arc::clone(&pool), false);
            unhealthy.close();
            assert!(!unhealthy.is_healthy());
        }
        assert_eq!(pool.total_idle_conns(), 0);

        {
            let _draining = SequentialLease::new(MockResource::new(), key, Arc::clone(&pool), true);
        }
        assert_eq!(pool.total_idle_conns(), 0);
    }
}
