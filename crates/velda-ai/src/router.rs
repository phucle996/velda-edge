use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::error::OpenAiErrorKind;

// QUIRK: 4093 is prime so gcd(skip, 4093) == 1 guarantees Maglev table construction terminates;
// 4093 * 2B = 8,186B stays L1d-resident and `h % 4093` compiles to magic mul+shr (zero `div`).
pub const AI_MAGLEV_M: usize = 4093;

#[derive(Debug, Clone)]
pub struct LlmEndpointSpec {
    pub addr: SocketAddr,
    pub weight: u32,
}

#[derive(Debug, Clone)]
pub struct LlmUpstreamSpec {
    pub id: String,
    pub endpoints: Vec<LlmEndpointSpec>,
    pub kv_cache_affinity: bool,
    pub max_inflight_per_endpoint: u32,
    pub ttft_timeout_ms: u64,
}

#[repr(C, align(64))]
pub struct LlmEndpointSlot {
    inflight: AtomicU32,
    pub max_inflight: u32,
    pub weight: u32,
    healthy: AtomicBool,
    pub addr: SocketAddr,
}

impl LlmEndpointSlot {
    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn set_healthy(&self, h: bool) {
        self.healthy.store(h, Ordering::Release);
    }

    #[inline(always)]
    pub fn inflight(&self) -> u32 {
        self.inflight.load(Ordering::Relaxed)
    }

    #[inline(always)]
    fn try_acquire(&self) -> bool {
        if !self.healthy.load(Ordering::Acquire) {
            return false;
        }
        if self.max_inflight == 0 {
            self.inflight.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        let mut cur = self.inflight.load(Ordering::Acquire);
        loop {
            if cur >= self.max_inflight {
                return false;
            }
            match self.inflight.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline(always)]
    pub fn release(&self) {
        self.inflight.fetch_sub(1, Ordering::Relaxed);
    }
}

#[repr(C, align(64))]
struct AlignedU32(AtomicU32);

#[repr(C, align(64))]
pub struct LlmUpstreamPool {
    pub endpoints: Box<[LlmEndpointSlot]>,
    ring: Box<[u16]>,
    rr_recip: u64,
    pub ttft_timeout_ms: u64,
    pub kv_cache_affinity: bool,
    rr_cursor: AlignedU32,
    pub id: Box<str>,
}

const _: () = {
    assert!(std::mem::align_of::<LlmEndpointSlot>() == 64);
    assert!(std::mem::size_of::<LlmEndpointSlot>() == 64);
    assert!(std::mem::align_of::<LlmUpstreamPool>() == 64);
    assert!(std::mem::offset_of!(LlmUpstreamPool, kv_cache_affinity) < 64);
    assert!(std::mem::offset_of!(LlmUpstreamPool, rr_cursor) == 64);
    assert!(std::mem::offset_of!(LlmUpstreamPool, id) == 128);
    assert!(std::mem::size_of::<LlmUpstreamPool>() == 192);
};

impl LlmUpstreamPool {
    pub fn build(spec: &LlmUpstreamSpec) -> Self {
        let slots: Vec<LlmEndpointSlot> = spec
            .endpoints
            .iter()
            .map(|e| LlmEndpointSlot {
                addr: e.addr,
                weight: e.weight.max(1),
                max_inflight: spec.max_inflight_per_endpoint,
                healthy: AtomicBool::new(true),
                inflight: AtomicU32::new(0),
            })
            .collect();
        let ring = build_maglev_ring(&slots);
        let n = slots.len().max(1) as u64;
        let rr_recip = (u64::MAX / n).wrapping_add(1);
        Self {
            id: spec.id.clone().into_boxed_str(),
            endpoints: slots.into_boxed_slice(),
            kv_cache_affinity: spec.kv_cache_affinity,
            ttft_timeout_ms: spec.ttft_timeout_ms,
            ring,
            rr_cursor: AlignedU32(AtomicU32::new(0)),
            rr_recip,
        }
    }

    pub fn select_endpoint(&self, prefix_hash: u64) -> Result<usize, OpenAiErrorKind> {
        let n = self.endpoints.len();
        if n == 0 {
            return Err(OpenAiErrorKind::ModelUnavailable);
        }
        let primary = if self.kv_cache_affinity && self.ring.len() == AI_MAGLEV_M {
            let slot = (prefix_hash % (AI_MAGLEV_M as u64)) as usize;
            self.ring[slot] as usize
        } else {
            let c = self.rr_cursor.0.fetch_add(1, Ordering::Relaxed) as u64;
            let lowbits = c.wrapping_mul(self.rr_recip);
            (((lowbits as u128) * (n as u128)) >> 64) as usize
        };

        if primary < n && self.endpoints[primary].try_acquire() {
            return Ok(primary);
        }
        let mut step = 1usize;
        while step < n {
            let mut idx = primary + step;
            if idx >= n {
                idx -= n;
            }
            if self.endpoints[idx].try_acquire() {
                return Ok(idx);
            }
            step += 1;
        }
        Err(OpenAiErrorKind::ModelUnavailable)
    }

    #[inline(always)]
    pub fn release_endpoint(&self, ep_idx: usize) {
        if let Some(ep) = self.endpoints.get(ep_idx) {
            ep.release();
        }
    }
}

fn fnv1a_pair(addr: SocketAddr, salt: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ salt;
    match addr {
        SocketAddr::V4(v4) => {
            for b in v4.ip().octets() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        SocketAddr::V6(v6) => {
            for b in v6.ip().octets() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    for b in addr.port().to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn build_maglev_ring(endpoints: &[LlmEndpointSlot]) -> Box<[u16]> {
    let n = endpoints.len();
    if n == 0 {
        return Box::new([]);
    }
    if n == 1 {
        return vec![0u16; AI_MAGLEV_M].into_boxed_slice();
    }

    let mut offset = Vec::with_capacity(n);
    let mut skip = Vec::with_capacity(n);
    let mut next = vec![0usize; n];
    for ep in endpoints {
        let h1 = fnv1a_pair(ep.addr, 0x9e37_79b9_7f4a_7c15);
        let h2 = fnv1a_pair(ep.addr, 0xbf58_476d_1ce4_e5b9);
        offset.push((h1 as usize) % AI_MAGLEV_M);
        skip.push(((h2 as usize) % (AI_MAGLEV_M - 1)) + 1);
    }

    let mut table = vec![u16::MAX; AI_MAGLEV_M];
    let mut filled = 0usize;
    while filled < AI_MAGLEV_M {
        for i in 0..n {
            let mut c = (offset[i] + next[i] * skip[i]) % AI_MAGLEV_M;
            while table[c] != u16::MAX {
                next[i] += 1;
                c = (offset[i] + next[i] * skip[i]) % AI_MAGLEV_M;
            }
            table[c] = i as u16;
            next[i] += 1;
            filled += 1;
            if filled == AI_MAGLEV_M {
                break;
            }
        }
    }
    table.into_boxed_slice()
}

pub const NO_MODEL_GUARDRAIL: u16 = u16::MAX;
pub const NO_MODEL_QUOTA: u32 = u32::MAX;

#[derive(Debug, Clone)]
pub struct ModelMappingSpec {
    pub model: String,
    pub model_id: u8,
    pub upstream_idx: u16,
    pub guardrail_idx: u16,
    pub quota_idx: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct CompiledModelSlot {
    pub quota_idx: u32,
    pub upstream_idx: u16,
    pub guardrail_idx: u16,
    pub model_id: u8,
}

#[repr(C)]
pub struct AiModelTable {
    mappings: Box<[(Box<[u8]>, CompiledModelSlot)]>,
}

impl AiModelTable {
    pub fn build(mappings_spec: &[ModelMappingSpec], upstream_count: usize) -> Self {
        let mut entries: Vec<(Box<[u8]>, CompiledModelSlot)> = mappings_spec
            .iter()
            .filter(|m| !m.model.trim().is_empty() && (m.upstream_idx as usize) < upstream_count)
            .map(|m| {
                (
                    m.model.trim().as_bytes().to_vec().into_boxed_slice(),
                    CompiledModelSlot {
                        quota_idx: m.quota_idx,
                        upstream_idx: m.upstream_idx,
                        guardrail_idx: m.guardrail_idx,
                        model_id: m.model_id,
                    },
                )
            })
            .collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        entries.dedup_by(|a, b| a.0 == b.0);
        Self {
            mappings: entries.into_boxed_slice(),
        }
    }

    #[inline]
    pub fn resolve_model(&self, model: &[u8]) -> Result<CompiledModelSlot, OpenAiErrorKind> {
        if model.is_empty() {
            return Err(OpenAiErrorKind::MissingModel);
        }
        match self
            .mappings
            .binary_search_by(|(m, _)| m.as_ref().cmp(model))
        {
            Ok(pos) => Ok(self.mappings[pos].1),
            Err(_) => Err(OpenAiErrorKind::ModelNotFound),
        }
    }

    #[inline(always)]
    pub fn mappings(&self) -> &[(Box<[u8]>, CompiledModelSlot)] {
        &self.mappings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::OpenAiErrorKind;

    #[test]
    fn router_exact_mapping_and_kv_affinity() {
        let pool = LlmUpstreamPool::build(&LlmUpstreamSpec {
            id: "gpu-a".into(),
            endpoints: vec![
                LlmEndpointSpec {
                    addr: "10.0.0.1:8000".parse().unwrap(),
                    weight: 1,
                },
                LlmEndpointSpec {
                    addr: "10.0.0.2:8000".parse().unwrap(),
                    weight: 1,
                },
            ],
            kv_cache_affinity: true,
            max_inflight_per_endpoint: 1,
            ttft_timeout_ms: 5_000,
        });
        let models = AiModelTable::build(
            &[ModelMappingSpec {
                model: "llama-3.3-70b".into(),
                model_id: 0,
                upstream_idx: 0,
                guardrail_idx: NO_MODEL_GUARDRAIL,
                quota_idx: NO_MODEL_QUOTA,
            }],
            1,
        );

        assert_eq!(
            models.resolve_model(b"llama-3.3-70b"),
            Ok(CompiledModelSlot {
                quota_idx: NO_MODEL_QUOTA,
                upstream_idx: 0,
                guardrail_idx: NO_MODEL_GUARDRAIL,
                model_id: 0,
            })
        );
        assert_eq!(
            models.resolve_model(b"gpt-4o"),
            Err(OpenAiErrorKind::ModelNotFound)
        );

        let ep1 = pool.select_endpoint(0xdead_beef).unwrap();
        let ep2 = pool.select_endpoint(0xdead_beef).unwrap();
        assert_ne!(ep1, ep2);
        assert_eq!(
            pool.select_endpoint(0xdead_beef),
            Err(OpenAiErrorKind::ModelUnavailable)
        );

        pool.release_endpoint(ep1);
        assert_eq!(pool.select_endpoint(0xdead_beef), Ok(ep1));
    }
}
