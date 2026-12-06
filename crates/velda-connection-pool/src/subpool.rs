use std::time::{Duration, Instant};

use crate::config::probed_max_idle_per_key;
use crate::resource::PoolableResource;

#[derive(Debug)]
pub struct SubPool<R> {
    idle_resources: Vec<R>,
    max_idle: usize,
    empty_since: Option<Instant>,
}

impl<R: PoolableResource> Default for SubPool<R> {
    fn default() -> Self {
        Self::new(probed_max_idle_per_key())
    }
}

impl<R: PoolableResource> SubPool<R> {
    pub fn new(max_idle: usize) -> Self {
        let max_idle = max_idle.max(1);
        Self {
            idle_resources: Vec::with_capacity(max_idle.min(16)),
            max_idle,
            empty_since: Some(Instant::now()),
        }
    }

    #[inline]
    pub fn empty_duration(&self) -> Duration {
        self.empty_since.map_or(Duration::ZERO, |t| t.elapsed())
    }

    pub fn set_max_idle(&mut self, max_idle: usize) {
        self.max_idle = max_idle.max(1);
        if self.idle_resources.len() > self.max_idle {
            let excess = self.idle_resources.len() - self.max_idle;
            for mut excess_res in self.idle_resources.drain(0..excess) {
                excess_res.close();
            }
        }
    }

    pub fn pop_candidate(
        &mut self,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now: Instant,
    ) -> Option<R> {
        // QUIRK: retire idle connections at 75% of idle_timeout to avoid racing remote peer keep-alive close.
        let safe_idle_cutoff = idle_timeout.saturating_mul(3) / 4;

        while let Some(resource) = self.idle_resources.pop() {
            let is_idle_valid =
                now.saturating_duration_since(resource.last_used_at()) <= safe_idle_cutoff;
            let is_lifetime_valid = match max_lifetime {
                Some(ttl) => now.saturating_duration_since(resource.created_at()) <= ttl,
                None => true,
            };

            if is_idle_valid && is_lifetime_valid {
                if self.idle_resources.is_empty() {
                    self.empty_since = Some(now);
                }
                return Some(resource);
            }
            let mut dead = resource;
            dead.close();
        }

        if self.idle_resources.is_empty() && self.empty_since.is_none() {
            self.empty_since = Some(now);
        }
        None
    }

    pub fn pop_random_candidate(
        &mut self,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
        now: Instant,
        seed: u32,
    ) -> Option<R> {
        let safe_idle_cutoff = idle_timeout.saturating_mul(3) / 4;

        while !self.idle_resources.is_empty() {
            let len = self.idle_resources.len();
            let idx = if len > 1 {
                ((seed as u64 * len as u64) >> 32) as usize
            } else {
                0
            };
            let resource = self.idle_resources.swap_remove(idx.min(len - 1));
            let is_idle_valid =
                now.saturating_duration_since(resource.last_used_at()) <= safe_idle_cutoff;
            let is_lifetime_valid = match max_lifetime {
                Some(ttl) => now.saturating_duration_since(resource.created_at()) <= ttl,
                None => true,
            };

            if is_idle_valid && is_lifetime_valid {
                if self.idle_resources.is_empty() {
                    self.empty_since = Some(now);
                }
                return Some(resource);
            }
            let mut dead = resource;
            dead.close();
        }

        if self.idle_resources.is_empty() && self.empty_since.is_none() {
            self.empty_since = Some(now);
        }
        None
    }

    pub fn acquire(&mut self, idle_timeout: Duration, max_lifetime: Option<Duration>) -> Option<R> {
        let now = Instant::now();
        while let Some(mut resource) = self.pop_candidate(idle_timeout, max_lifetime, now) {
            if resource.is_healthy() {
                resource.touch_at(now);
                return Some(resource);
            }
            resource.close();
        }
        None
    }

    #[inline]
    pub fn release(&mut self, mut resource: R) {
        if self.idle_resources.len() < self.max_idle {
            self.empty_since = None;
            self.idle_resources.push(resource);
        } else {
            resource.close();
        }
    }

    #[inline]
    pub fn push_or_spill(&mut self, resource: R) -> Option<R> {
        self.empty_since = None;
        if self.idle_resources.len() < self.max_idle {
            self.idle_resources.push(resource);
            None
        } else {
            let coldest = self.idle_resources.remove(0);
            self.idle_resources.push(resource);
            Some(coldest)
        }
    }

    pub fn evict_expired(
        &mut self,
        idle_timeout: Duration,
        max_lifetime: Option<Duration>,
    ) -> usize {
        let now = Instant::now();
        let initial_len = self.idle_resources.len();
        self.idle_resources.retain_mut(|res| {
            let is_idle_valid = now.saturating_duration_since(res.last_used_at()) <= idle_timeout;
            let is_lifetime_valid = match max_lifetime {
                Some(ttl) => now.saturating_duration_since(res.created_at()) <= ttl,
                None => true,
            };

            if res.is_healthy() && is_idle_valid && is_lifetime_valid {
                true
            } else {
                res.close();
                false
            }
        });

        if self.idle_resources.is_empty() && self.empty_since.is_none() {
            self.empty_since = Some(now);
        }

        initial_len - self.idle_resources.len()
    }

    pub fn drain_all(&mut self) -> usize {
        let count = self.idle_resources.len();
        for mut res in self.idle_resources.drain(..) {
            res.close();
        }
        self.empty_since = Some(Instant::now());
        count
    }

    #[inline]
    pub fn clear(&mut self) {
        self.drain_all();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.idle_resources.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.idle_resources.is_empty()
    }
}
