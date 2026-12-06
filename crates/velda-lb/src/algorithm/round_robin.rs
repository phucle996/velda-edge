use std::sync::atomic::{AtomicUsize, Ordering};

use velda_core::Endpoint;

use crate::context::SelectionContext;
use crate::{LoadBalancer, current_shard_id};

#[repr(align(64))]
#[derive(Debug, Default)]
struct ShardCounter {
    index: AtomicUsize,
}

#[derive(Debug)]
pub struct RoundRobin {
    shards: Box<[ShardCounter]>,
}

impl Default for RoundRobin {
    fn default() -> Self {
        Self::new()
    }
}

impl RoundRobin {
    #[inline]
    pub fn new() -> Self {
        Self::with_workers(velda_core::hardware::global_hardware_topology().worker_threads)
    }

    pub fn with_workers(workers: usize) -> Self {
        let count = workers.max(1).next_power_of_two();
        let shards = (0..count)
            .map(|_| ShardCounter {
                index: AtomicUsize::new(0),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self { shards }
    }
}

impl LoadBalancer for RoundRobin {
    fn select_index(&self, endpoints: &[Endpoint], _ctx: &SelectionContext<'_>) -> Option<usize> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some(0);
        }

        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        let idx = self.shards[shard_idx].index.fetch_add(1, Ordering::Relaxed);

        if n & (n - 1) == 0 {
            Some(idx & (n - 1))
        } else {
            Some(idx % n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distribution() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep3 = Endpoint::from_v4([10, 0, 0, 3], 8080, 1);
        let endpoints = vec![ep1, ep2, ep3];

        let balancer = RoundRobin::new();
        let ctx = SelectionContext::NONE;

        assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), ep1);
        assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), ep2);
        assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), ep3);
        assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), ep1);
    }

    #[test]
    fn worker_scaling() {
        let endpoints = vec![Endpoint::from_v4([10, 0, 0, 1], 8080, 1)];
        let ctx = SelectionContext::NONE;

        for workers in [1, 2, 4, 8, 16, 64] {
            let rr = RoundRobin::with_workers(workers);
            assert_eq!(rr.shards.len(), workers.next_power_of_two());
            assert!(rr.select(&endpoints, &ctx).is_some());
        }
    }
}
