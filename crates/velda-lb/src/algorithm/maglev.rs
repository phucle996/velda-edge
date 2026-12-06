use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use velda_core::Endpoint;
use velda_core::memory::{ArenaRegion, FLAG_LOCAL, OwnerId, register_global_owner};

use super::hash::{endpoints_fingerprint, fnv1a_hash};
use crate::LoadBalancer;
use crate::context::SelectionContext;

pub const MAGLEV_TABLE_SIZE: usize = 65537;
pub const MAX_MAGLEV_TABLE_SIZE: usize = i32::MAX as usize;

#[derive(Default)]
struct MaglevState {
    table: Option<ArenaRegion<u32>>,
    fingerprint: u64,
    endpoints_ptr: usize,
    endpoints_len: usize,
}

pub struct Maglev {
    state: ArcSwap<MaglevState>,
    rebuild_lock: Mutex<()>,
    table_size: usize,
    owner: OwnerId,
}

impl Default for Maglev {
    fn default() -> Self {
        Self::new(MAGLEV_TABLE_SIZE)
    }
}

fn is_prime(n: usize) -> bool {
    if n <= 1 {
        return false;
    }
    if n <= 3 {
        return true;
    }
    if n.is_multiple_of(2) || n.is_multiple_of(3) {
        return false;
    }
    let mut i = 5usize;
    while let Some(sq) = i.checked_mul(i)
        && sq <= n
    {
        if n.is_multiple_of(i) || n.is_multiple_of(i + 2) {
            return false;
        }
        i += 6;
    }
    true
}

fn next_prime(mut n: usize) -> usize {
    if n <= 2 {
        return 2;
    }
    if n >= MAX_MAGLEV_TABLE_SIZE {
        return MAX_MAGLEV_TABLE_SIZE;
    }
    if n.is_multiple_of(2) {
        n += 1;
    }
    while !is_prime(n) {
        n = match n.checked_add(2) {
            Some(next) if next <= MAX_MAGLEV_TABLE_SIZE => next,
            _ => return MAX_MAGLEV_TABLE_SIZE,
        };
    }
    n
}

impl Maglev {
    pub fn new(table_size: usize) -> Self {
        // QUIRK: Maglev table size must be prime so gcd(skip, M) == 1 prevents probe cycle hangs.
        let prime_table_size = next_prime(table_size.clamp(3, MAX_MAGLEV_TABLE_SIZE));
        Self {
            state: ArcSwap::from_pointee(MaglevState::default()),
            rebuild_lock: Mutex::new(()),
            table_size: prime_table_size,
            owner: register_global_owner("lb_maglev"),
        }
    }

    #[cold]
    #[inline(never)]
    fn build_table(owner: OwnerId, endpoints: &[Endpoint], m: usize) -> Option<ArenaRegion<u32>> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        assert!((3..=MAX_MAGLEV_TABLE_SIZE).contains(&m) && is_prime(m));
        assert!(n < u32::MAX as usize);

        let mut offset = Vec::with_capacity(n);
        let mut skip = Vec::with_capacity(n);

        for ep in endpoints {
            let h1 = fnv1a_hash(&ep.ip.to_be_bytes()) ^ (u16::from_be(ep.port_be) as u64);
            let h2 = h1.wrapping_mul(0x517cc1b727220a95).wrapping_add(1);

            offset.push(((h1 as u128) % (m as u128)) as usize);
            skip.push((((h2 as u128) % ((m - 1) as u128)) as usize) + 1);
        }

        let mut table = ArenaRegion::<u32>::zeroed(owner, m, FLAG_LOCAL);
        table.fill(u32::MAX);
        let mut next = vec![0usize; n];
        let mut filled = 0usize;

        let weights: Vec<u32> = endpoints.iter().map(|e| e.weight.clamp(1, 100)).collect();
        let mut remaining_weights = weights.clone();

        while filled < m {
            let mut total_weight = 0u32;
            for i in 0..n {
                if remaining_weights[i] == 0 {
                    continue;
                }
                total_weight = total_weight.saturating_add(remaining_weights[i]);
                remaining_weights[i] -= 1;

                let mut c = ((offset[i] as u128 + (next[i] as u128) * (skip[i] as u128))
                    % (m as u128)) as usize;
                let mut probes = 0usize;
                while table[c] != u32::MAX && probes < m {
                    next[i] += 1;
                    let sum = c + skip[i];
                    c = if sum >= m { sum - m } else { sum };
                    probes += 1;
                }

                if table[c] == u32::MAX {
                    table[c] = i as u32;
                    next[i] += 1;
                    filled += 1;
                }

                if filled == m {
                    break;
                }
            }

            if total_weight == 0 {
                remaining_weights.clone_from_slice(&weights);
            }
        }

        for entry in table.as_mut_slice() {
            if *entry == u32::MAX {
                *entry = 0;
            }
        }

        Some(table)
    }

    #[cold]
    #[inline(never)]
    fn lookup_custom(&self, table: &[u32], key: u64, n: usize) -> Option<usize> {
        let idx = (key as usize) % self.table_size;
        let ep_idx = table[idx] as usize;
        Some(if ep_idx < n { ep_idx } else { 0 })
    }

    #[inline(always)]
    fn lookup(&self, table: &[u32], key: u64, n: usize) -> Option<usize> {
        if self.table_size != MAGLEV_TABLE_SIZE {
            return self.lookup_custom(table, key, n);
        }
        let idx = (key as usize) % MAGLEV_TABLE_SIZE;
        let ep_idx = table[idx] as usize;
        Some(if ep_idx < n { ep_idx } else { 0 })
    }

    #[cold]
    #[inline(never)]
    fn rebuild_and_select(
        &self,
        endpoints: &[Endpoint],
        fp: u64,
        ptr: usize,
        key: u64,
        n: usize,
    ) -> Option<usize> {
        let _guard = self
            .rebuild_lock
            .lock()
            .unwrap_or_else(|poison_err| poison_err.into_inner());

        let current = self.state.load();
        if current.fingerprint == fp
            && let Some(table) = current.table.as_deref()
            && table.len() == self.table_size
        {
            return self.lookup(table, key, n);
        }

        let table = Self::build_table(self.owner, endpoints, self.table_size);
        let selected = table.as_deref().and_then(|t| self.lookup(t, key, n));
        let new_state = MaglevState {
            table,
            fingerprint: fp,
            endpoints_ptr: ptr,
            endpoints_len: n,
        };
        self.state.store(Arc::new(new_state));
        selected
    }
}

impl LoadBalancer for Maglev {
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
            && let Some(table) = current.table.as_deref()
            && table.len() == self.table_size
        {
            return self.lookup(table, key, n);
        }

        let fp = ctx
            .topology_version
            .unwrap_or_else(|| endpoints_fingerprint(endpoints));

        if current.fingerprint == fp
            && let Some(table) = current.table.as_deref()
            && table.len() == self.table_size
        {
            return self.lookup(table, key, n);
        }

        self.rebuild_and_select(endpoints, fp, ptr, key, n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistency() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 3], 8080, 1),
        ];

        let balancer = Maglev::new(257);
        let ctx = SelectionContext::with_hash(123456789u64);
        let initial_choice = *balancer.select(&endpoints, &ctx).unwrap();

        for _ in 0..1_000 {
            assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), initial_choice);
        }
    }

    #[test]
    fn auto_prime() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
        ];

        let balancer = Maglev::new(100);
        assert_eq!(balancer.table_size, 101);
        assert!(
            balancer
                .select(&endpoints, &SelectionContext::with_hash(42))
                .is_some()
        );
    }

    #[test]
    fn prime_bounds() {
        assert_eq!(next_prime(0), 2);
        assert_eq!(next_prime(3), 3);
        assert_eq!(next_prime(MAGLEV_TABLE_SIZE), MAGLEV_TABLE_SIZE);
        assert_eq!(next_prime(usize::MAX), MAX_MAGLEV_TABLE_SIZE);
        assert!(is_prime(MAX_MAGLEV_TABLE_SIZE));
        assert!(!is_prime(MAX_MAGLEV_TABLE_SIZE - 1));
    }

    #[test]
    fn mod_65537() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 3], 8080, 1),
        ];
        let balancer = Maglev::default();
        assert!(
            balancer
                .select_index(&endpoints, &SelectionContext::NONE)
                .is_some()
        );
        let snap = balancer.state.load();
        let table = snap.table.as_deref().unwrap();
        assert_eq!(table.len(), MAGLEV_TABLE_SIZE);
        assert!(table.iter().all(|&v| (v as usize) < endpoints.len()));

        for key in [
            0u64,
            1,
            65_535,
            65_536,
            65_537,
            65_538,
            u32::MAX as u64,
            u64::MAX - 1,
            u64::MAX,
        ] {
            let expected_idx = ((key as u128) % (MAGLEV_TABLE_SIZE as u128)) as usize;
            let got = balancer
                .select_index(&endpoints, &SelectionContext::with_hash(key))
                .unwrap();
            assert_eq!(got, table[expected_idx] as usize);
        }
    }
}
