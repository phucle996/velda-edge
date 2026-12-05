use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use velda_core::Endpoint;

use super::hash::{endpoints_fingerprint, fnv1a_hash};
use crate::LoadBalancer;
use crate::context::SelectionContext;

const VNODES_PER_WEIGHT_UNIT: u32 = 4;

#[derive(Clone, Copy, Debug)]
struct Vnode {
    hash: u64,
    endpoint_idx: usize,
}

#[derive(Default)]
struct RingState {
    ring: Vec<Vnode>,
    fingerprint: u64,
    endpoints_ptr: usize,
    endpoints_len: usize,
}

pub struct RingHash {
    state: ArcSwap<RingState>,
    rebuild_lock: Mutex<()>,
}

impl Default for RingHash {
    fn default() -> Self {
        Self::new()
    }
}

impl RingHash {
    pub fn new() -> Self {
        Self {
            state: ArcSwap::from_pointee(RingState::default()),
            rebuild_lock: Mutex::new(()),
        }
    }

    fn rebuild_ring(endpoints: &[Endpoint]) -> Vec<Vnode> {
        let total_vnodes: usize = endpoints
            .iter()
            .map(|ep| (ep.weight.clamp(1, 100) * VNODES_PER_WEIGHT_UNIT) as usize)
            .sum();
        let mut vnodes = Vec::with_capacity(total_vnodes);

        for (idx, ep) in endpoints.iter().enumerate() {
            let num_vnodes = ep.weight.clamp(1, 100) * VNODES_PER_WEIGHT_UNIT;
            let mut seed = [0u8; 22];
            seed[..16].copy_from_slice(&ep.ip.to_be_bytes());
            seed[16..18].copy_from_slice(&ep.port_be.to_be_bytes());

            for v in 0..num_vnodes {
                seed[18..22].copy_from_slice(&v.to_be_bytes());
                vnodes.push(Vnode {
                    hash: fnv1a_hash(&seed),
                    endpoint_idx: idx,
                });
            }
        }

        vnodes.sort_by_key(|v| v.hash);
        vnodes
    }

    #[inline(always)]
    fn lookup(ring: &[Vnode], key: u64, n: usize) -> Option<usize> {
        let idx = match ring.binary_search_by_key(&key, |v| v.hash) {
            Ok(i) => i,
            Err(i) if i >= ring.len() => 0,
            Err(i) => i,
        };
        let ep_idx = ring[idx].endpoint_idx;
        Some(if ep_idx < n { ep_idx } else { 0 })
    }
}

impl LoadBalancer for RingHash {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some(0);
        }

        let current = self.state.load();
        let ptr = endpoints.as_ptr() as usize;
        let key = ctx.hash_key.unwrap_or(0);

        if ((current.endpoints_ptr == ptr && current.endpoints_len == n)
            || ctx
                .topology_version
                .is_some_and(|v| v == current.fingerprint))
            && !current.ring.is_empty()
        {
            return Self::lookup(&current.ring, key, n);
        }

        let fp = ctx
            .topology_version
            .unwrap_or_else(|| endpoints_fingerprint(endpoints));

        if current.fingerprint == fp && !current.ring.is_empty() {
            return Self::lookup(&current.ring, key, n);
        }

        let _guard = self
            .rebuild_lock
            .lock()
            .unwrap_or_else(|poison_err| poison_err.into_inner());

        let current = self.state.load();
        if current.fingerprint == fp && !current.ring.is_empty() {
            return Self::lookup(&current.ring, key, n);
        }

        let new_state = RingState {
            ring: Self::rebuild_ring(endpoints),
            fingerprint: fp,
            endpoints_ptr: ptr,
            endpoints_len: n,
        };
        let selected = Self::lookup(&new_state.ring, key, n);
        self.state.store(Arc::new(new_state));
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistency() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 2),
            Endpoint::from_v4([10, 0, 0, 3], 8080, 1),
        ];

        let balancer = RingHash::new();
        let ctx = SelectionContext::with_hash(987654321u64);
        let initial_choice = *balancer.select(&endpoints, &ctx).unwrap();

        for _ in 0..1_000 {
            assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), initial_choice);
        }
    }
}
