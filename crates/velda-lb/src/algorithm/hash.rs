use velda_core::Endpoint;

use crate::LoadBalancer;
use crate::context::SelectionContext;

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

#[inline(always)]
pub fn fnv1a_hash(data: &[u8]) -> u64 {
    let mut hash: u64 = FNV_OFFSET;
    let chunks = data.chunks_exact(8);
    let remainder = chunks.remainder();

    for chunk in chunks {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        hash ^= word;
        hash = hash.wrapping_mul(FNV_PRIME).rotate_left(31);
    }

    for &b in remainder {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash ^ (hash >> 32)
}

pub(crate) fn endpoints_fingerprint(endpoints: &[Endpoint]) -> u64 {
    let mut fp = FNV_OFFSET;
    for ep in endpoints {
        let addr_hash = fnv1a_hash(&ep.ip.to_be_bytes()) ^ (u16::from_be(ep.port_be) as u64);
        fp ^= addr_hash ^ (ep.weight as u64);
        fp = fp.wrapping_mul(FNV_PRIME);
    }
    fp
}

#[derive(Debug, Default)]
pub struct IpHash;

impl IpHash {
    pub const fn new() -> Self {
        Self
    }

    #[inline]
    pub fn hash_ip_u128(ip: u128) -> u64 {
        let hi = (ip >> 64) as u64;
        let lo = ip as u64;
        let h = (FNV_OFFSET ^ hi).wrapping_mul(FNV_PRIME) ^ lo;
        let h = h.wrapping_mul(FNV_PRIME);
        h ^ (h >> 32)
    }
}

impl LoadBalancer for IpHash {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some(0);
        }

        let hash_val = if let Some(key) = ctx.hash_key {
            key
        } else if let Some(client_ip) = ctx.client_ip {
            Self::hash_ip_u128(client_ip)
        } else if let Some(bytes) = ctx.hash_bytes {
            fnv1a_hash(bytes)
        } else {
            0
        };

        if n & (n - 1) == 0 {
            Some((hash_val as usize) & (n - 1))
        } else {
            Some(super::random::fast_reduce(hash_val, n))
        }
    }
}

#[derive(Debug, Default)]
pub struct GenericHash;

impl GenericHash {
    pub const fn new() -> Self {
        Self
    }
}

impl LoadBalancer for GenericHash {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some(0);
        }

        let hash_val = if let Some(key) = ctx.hash_key {
            key
        } else if let Some(bytes) = ctx.hash_bytes {
            fnv1a_hash(bytes)
        } else {
            0
        };

        if n & (n - 1) == 0 {
            Some((hash_val as usize) & (n - 1))
        } else {
            Some(super::random::fast_reduce(hash_val, n))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_hash_consistency() {
        let endpoints = vec![
            Endpoint::from_v4([10, 0, 0, 1], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 2], 8080, 1),
            Endpoint::from_v4([10, 0, 0, 3], 8080, 1),
        ];

        let balancer = IpHash::new();
        let client_ip = velda_core::lut::ip::encode_ipv4_u128(0xC0A8_0164);
        let ctx = SelectionContext::with_client_ip(client_ip);

        let initial_choice = *balancer.select(&endpoints, &ctx).unwrap();
        for _ in 0..100 {
            assert_eq!(*balancer.select(&endpoints, &ctx).unwrap(), initial_choice);
        }
    }
}
