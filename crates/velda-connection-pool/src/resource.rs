use std::fmt;

use velda_core::clock::coarse_millis;

pub trait PoolableResource: Send + Sync + fmt::Debug + 'static {
    fn is_healthy(&self) -> bool;

    fn close(&mut self);

    #[inline]
    fn created_at_ms(&self) -> u64 {
        coarse_millis()
    }

    #[inline]
    fn last_used_at_ms(&self) -> u64 {
        coarse_millis()
    }

    #[inline]
    fn touch(&mut self) {}

    #[inline]
    fn touch_at_ms(&mut self, _now_ms: u64) {}
}

impl<T: PoolableResource + ?Sized> PoolableResource for Box<T> {
    #[inline]
    fn is_healthy(&self) -> bool {
        (**self).is_healthy()
    }

    #[inline]
    fn created_at_ms(&self) -> u64 {
        (**self).created_at_ms()
    }

    #[inline]
    fn last_used_at_ms(&self) -> u64 {
        (**self).last_used_at_ms()
    }

    #[inline]
    fn touch(&mut self) {
        (**self).touch();
    }

    #[inline]
    fn touch_at_ms(&mut self, now_ms: u64) {
        (**self).touch_at_ms(now_ms);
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

    use super::*;
    use crate::lease::SequentialLease;
    use crate::pool::PoolManager;

    #[derive(Debug)]
    struct MockResource {
        healthy: AtomicBool,
        created_at_ms: u64,
        last_used_at_ms: u64,
        closed: AtomicBool,
    }

    impl MockResource {
        fn new() -> Self {
            let now = coarse_millis();
            Self {
                healthy: AtomicBool::new(true),
                created_at_ms: now,
                last_used_at_ms: now,
                closed: AtomicBool::new(false),
            }
        }
    }

    impl PoolableResource for MockResource {
        fn is_healthy(&self) -> bool {
            self.healthy.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire)
        }

        fn created_at_ms(&self) -> u64 {
            self.created_at_ms
        }

        fn last_used_at_ms(&self) -> u64 {
            self.last_used_at_ms
        }

        fn touch(&mut self) {
            self.last_used_at_ms = coarse_millis();
        }

        fn touch_at_ms(&mut self, now_ms: u64) {
            self.last_used_at_ms = now_ms;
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
        assert!(boxed.created_at_ms() <= coarse_millis());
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
        let before = lease.last_used_at_ms();
        lease.touch_at_ms(before + 50);
        assert_eq!(lease.last_used_at_ms(), before + 50);
        assert!(lease.into_inner().is_some());

        let lease2 =
            SequentialLease::new(MockResource::new(), key.clone(), Arc::clone(&pool), true);
        drop(lease2);
        assert_eq!(pool.total_idle_conns(), 0);
    }
}
