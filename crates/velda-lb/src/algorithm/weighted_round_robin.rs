use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use velda_core::Endpoint;

use crate::context::SelectionContext;
use crate::{LoadBalancer, current_shard_id};

#[repr(align(64))]
struct SwrrShard {
    mutex: Mutex<SwrrState>,
}

pub struct WeightedRoundRobin {
    shards: Box<[SwrrShard]>,
}

#[derive(Default)]
struct SwrrState {
    current_weights: Vec<i64>,
}

impl Default for WeightedRoundRobin {
    fn default() -> Self {
        Self::new()
    }
}

impl WeightedRoundRobin {
    pub fn new() -> Self {
        Self::for_workload(
            velda_core::hardware::global_hardware_topology().worker_threads,
            0,
        )
    }

    pub fn with_workers(workers: usize) -> Self {
        Self::for_workload(workers, 0)
    }

    pub fn for_workload(workers: usize, _endpoint_count: usize) -> Self {
        let count = workers.max(1).next_power_of_two();
        let shards = (0..count)
            .map(|_| SwrrShard {
                mutex: Mutex::new(SwrrState::default()),
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();

        Self { shards }
    }
}

impl LoadBalancer for WeightedRoundRobin {
    fn select_index(&self, endpoints: &[Endpoint], _ctx: &SelectionContext<'_>) -> Option<usize> {
        if endpoints.is_empty() {
            return None;
        }
        if endpoints.len() == 1 {
            return Some(0);
        }

        let shard_idx = current_shard_id() & (self.shards.len() - 1);
        let mut lock = self.shards[shard_idx]
            .mutex
            .lock()
            .unwrap_or_else(|poison_err| poison_err.into_inner());
        if lock.current_weights.len() != endpoints.len() {
            lock.current_weights.clear();
            lock.current_weights.resize(endpoints.len(), 0);
        }

        let total_weight: i64 = endpoints.iter().map(|e| e.weight as i64).sum();
        if total_weight <= 0 {
            static FALLBACK_COUNTER: AtomicUsize = AtomicUsize::new(0);
            return Some(FALLBACK_COUNTER.fetch_add(1, Ordering::Relaxed) % endpoints.len());
        }

        let mut best_idx = 0;
        let mut max_weight = i64::MIN;
        for (i, ep) in endpoints.iter().enumerate() {
            lock.current_weights[i] += ep.weight as i64;
            if lock.current_weights[i] > max_weight {
                max_weight = lock.current_weights[i];
                best_idx = i;
            }
        }
        lock.current_weights[best_idx] -= total_weight;
        Some(best_idx)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::*;

    #[test]
    fn smooth_distribution() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 5);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep3 = Endpoint::from_v4([10, 0, 0, 3], 8080, 1);
        let endpoints = vec![ep1, ep2, ep3];

        let balancer = WeightedRoundRobin::new();
        let ctx = SelectionContext::NONE;

        let mut counts = HashMap::new();
        let mut sequence = Vec::new();
        for _ in 0..7 {
            let selected = balancer.select(&endpoints, &ctx).unwrap();
            let addr = (selected.ip, selected.port_be);
            *counts.entry(addr).or_insert(0) += 1;
            sequence.push(addr);
        }

        let k1 = (ep1.ip, ep1.port_be);
        let k2 = (ep2.ip, ep2.port_be);
        let k3 = (ep3.ip, ep3.port_be);

        assert_eq!(counts.get(&k1), Some(&5));
        assert_eq!(counts.get(&k2), Some(&1));
        assert_eq!(counts.get(&k3), Some(&1));
        assert_eq!(sequence, vec![k1, k1, k2, k1, k3, k1, k1]);
    }

    #[test]
    fn poisoned_mutex() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
        ];

        let balancer = Arc::new(WeightedRoundRobin::new());
        let b_clone = Arc::clone(&balancer);
        let _ = std::thread::spawn(move || {
            for s in &b_clone.shards {
                let _lock = s.mutex.lock().unwrap();
            }
            panic!("poison mutexes");
        })
        .join();

        assert!(
            balancer
                .select(&endpoints, &SelectionContext::NONE)
                .is_some()
        );
    }

    #[test]
    fn with_workers() {
        let endpoints = vec![Endpoint::from_v4([10, 0, 0, 1], 8080, 1)];
        let ctx = SelectionContext::NONE;

        for workers in [1, 2, 4, 8, 16, 64] {
            let swrr = WeightedRoundRobin::with_workers(workers);
            assert_eq!(swrr.shards.len(), workers.next_power_of_two());
            assert!(swrr.select(&endpoints, &ctx).is_some());
        }
    }

    #[test]
    fn zero_weight() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 0),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 0),
        ];
        let balancer = WeightedRoundRobin::new();
        let ctx = SelectionContext::NONE;

        assert!(balancer.select_index(&endpoints, &ctx).is_some());
        assert!(balancer.select_index(&endpoints, &ctx).is_some());
    }
}
