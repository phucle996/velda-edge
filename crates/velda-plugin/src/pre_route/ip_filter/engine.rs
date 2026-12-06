use super::config::IpNetwork;
use super::stream::ParsedIp;

#[inline]
pub fn match_cidr_v4_64(ip: u32, nets: &[u32], masks: &[u32]) -> bool {
    let (n_chunks, n_rem) = nets.as_chunks::<2>();
    let (m_chunks, m_rem) = masks.as_chunks::<2>();
    let ip64 = ((ip as u64) << 32) | (ip as u64);

    for (n_pair, m_pair) in n_chunks.iter().zip(m_chunks.iter()) {
        let m64 = ((m_pair[1] as u64) << 32) | (m_pair[0] as u64);
        let n64 = ((n_pair[1] as u64) << 32) | (n_pair[0] as u64);
        let diff = (ip64 & m64) ^ n64;
        if (diff as u32) == 0 || (diff >> 32) == 0 {
            return true;
        }
    }

    if !n_rem.is_empty() && !m_rem.is_empty() {
        return (ip & m_rem[0]) == n_rem[0];
    }
    false
}

// SAFETY: Caller must execute on x86_64 where SSE2 is baseline-enabled.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn match_cidr_v4_sse2(ip: u32, nets: &[u32], masks: &[u32]) -> bool {
    use std::arch::x86_64::*;

    let (n_chunks, n_rem) = nets.as_chunks::<4>();
    let (m_chunks, m_rem) = masks.as_chunks::<4>();
    let v_ip = _mm_set1_epi32(ip as i32);

    for (n_chunk, m_chunk) in n_chunks.iter().zip(m_chunks.iter()) {
        // SAFETY: `n_chunk` and `m_chunk` are `[u32; 4]` (16 bytes); unaligned 128-bit load is valid.
        unsafe {
            let v_mask = _mm_loadu_si128(m_chunk.as_ptr() as *const __m128i);
            let v_net = _mm_loadu_si128(n_chunk.as_ptr() as *const __m128i);
            let v_masked = _mm_and_si128(v_ip, v_mask);
            let v_cmp = _mm_cmpeq_epi32(v_masked, v_net);
            if _mm_movemask_epi8(v_cmp) != 0 {
                return true;
            }
        }
    }

    match_cidr_v4_64(ip, n_rem, m_rem)
}

// SAFETY: Caller must compile and run with `avx2` enabled on x86_64.
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[target_feature(enable = "avx2")]
unsafe fn match_cidr_v4_avx2(ip: u32, nets: &[u32], masks: &[u32]) -> bool {
    use std::arch::x86_64::*;

    let (n_chunks, n_rem) = nets.as_chunks::<8>();
    let (m_chunks, m_rem) = masks.as_chunks::<8>();
    let v_ip = _mm256_set1_epi32(ip as i32);

    for (n_chunk, m_chunk) in n_chunks.iter().zip(m_chunks.iter()) {
        // SAFETY: `n_chunk` and `m_chunk` are `[u32; 8]` (32 bytes); unaligned 256-bit load is valid.
        unsafe {
            let v_mask = _mm256_loadu_si256(m_chunk.as_ptr() as *const __m256i);
            let v_net = _mm256_loadu_si256(n_chunk.as_ptr() as *const __m256i);
            let v_masked = _mm256_and_si256(v_ip, v_mask);
            let v_cmp = _mm256_cmpeq_epi32(v_masked, v_net);
            if _mm256_movemask_epi8(v_cmp) != 0 {
                return true;
            }
        }
    }

    if n_rem.len() >= 4 && m_rem.len() >= 4 {
        // SAFETY: SSE2 is baseline on x86_64.
        unsafe { match_cidr_v4_sse2(ip, n_rem, m_rem) }
    } else {
        match_cidr_v4_64(ip, n_rem, m_rem)
    }
}

#[inline]
pub fn match_cidr_v4(ip: u32, nets: &[u32], masks: &[u32]) -> bool {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        if nets.len() >= 8 && masks.len() >= 8 {
            // SAFETY: `target_feature = "avx2"` is enabled by cfg gate.
            return unsafe { match_cidr_v4_avx2(ip, nets, masks) };
        }
        if nets.len() >= 4 && masks.len() >= 4 {
            // SAFETY: SSE2 is baseline on x86_64.
            return unsafe { match_cidr_v4_sse2(ip, nets, masks) };
        }
    }
    #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
    {
        if nets.len() >= 4 && masks.len() >= 4 {
            // SAFETY: SSE2 is baseline on x86_64.
            return unsafe { match_cidr_v4_sse2(ip, nets, masks) };
        }
    }
    match_cidr_v4_64(ip, nets, masks)
}

fn compact_and_sort_v4(rules: &[(u32, u32)]) -> Vec<(u32, u32)> {
    if rules.is_empty() {
        return Vec::new();
    }
    let mut deduplicated: Vec<(u32, u32)> = rules.to_vec();
    deduplicated.sort_unstable_by_key(|&(net, mask)| (mask.count_ones(), net));
    deduplicated.dedup();

    let mut compacted: Vec<(u32, u32)> = Vec::with_capacity(deduplicated.len());
    for &(net, mask) in &deduplicated {
        let is_subsumed = compacted
            .iter()
            .any(|&(parent_net, parent_mask)| (net & parent_mask) == parent_net);
        if !is_subsumed {
            compacted.push((net, mask));
        }
    }
    compacted
}

fn compact_and_sort_v6(rules: &[(u128, u128)]) -> Vec<(u128, u128)> {
    if rules.is_empty() {
        return Vec::new();
    }
    let mut deduplicated: Vec<(u128, u128)> = rules.to_vec();
    deduplicated.sort_unstable_by_key(|&(net, mask)| (mask.count_ones(), net));
    deduplicated.dedup();

    let mut compacted: Vec<(u128, u128)> = Vec::with_capacity(deduplicated.len());
    for &(net, mask) in &deduplicated {
        let is_subsumed = compacted
            .iter()
            .any(|&(parent_net, parent_mask)| (net & parent_mask) == parent_net);
        if !is_subsumed {
            compacted.push((net, mask));
        }
    }
    compacted
}

#[derive(Debug, Clone, Default)]
pub struct IpFilterEngine {
    exact_v4: Vec<u32>,
    exact_v6: Vec<u128>,
    subnet_v4_nets: Vec<u32>,
    subnet_v4_masks: Vec<u32>,
    subnet_v6: Vec<(u128, u128)>,
}

impl IpFilterEngine {
    pub fn from_cidrs(cidrs: &[IpNetwork]) -> Self {
        let mut exact_v4 = Vec::new();
        let mut exact_v6 = Vec::new();
        let mut raw_subnet_v4 = Vec::new();
        let mut raw_subnet_v6 = Vec::new();

        for cidr in cidrs {
            match *cidr {
                IpNetwork::V4 { net, mask } => {
                    if mask == !0u32 {
                        exact_v4.push(net);
                    } else {
                        raw_subnet_v4.push((net, mask));
                    }
                }
                IpNetwork::V6 { net, mask } => {
                    if mask == !0u128 {
                        exact_v6.push(net);
                    } else {
                        raw_subnet_v6.push((net, mask));
                    }
                }
            }
        }

        exact_v4.sort_unstable();
        exact_v4.dedup();

        exact_v6.sort_unstable();
        exact_v6.dedup();

        let compacted_v4 = compact_and_sort_v4(&raw_subnet_v4);
        let compacted_v6 = compact_and_sort_v6(&raw_subnet_v6);

        let (subnet_v4_nets, subnet_v4_masks) = compacted_v4.into_iter().unzip();

        Self {
            exact_v4,
            exact_v6,
            subnet_v4_nets,
            subnet_v4_masks,
            subnet_v6: compacted_v6,
        }
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.exact_v4.is_empty()
            && self.subnet_v4_nets.is_empty()
            && self.exact_v6.is_empty()
            && self.subnet_v6.is_empty()
    }

    #[inline]
    pub fn matches_v4(&self, ip: u32) -> bool {
        if !self.exact_v4.is_empty() {
            if self.exact_v4.len() <= 16 {
                if self.exact_v4.contains(&ip) {
                    return true;
                }
            } else if self.exact_v4.binary_search(&ip).is_ok() {
                return true;
            }
        }

        if !self.subnet_v4_nets.is_empty() {
            return match_cidr_v4(ip, &self.subnet_v4_nets, &self.subnet_v4_masks);
        }

        false
    }

    #[inline]
    pub fn matches_v6(&self, ip: u128) -> bool {
        if !self.exact_v6.is_empty() {
            if self.exact_v6.len() <= 16 {
                if self.exact_v6.contains(&ip) {
                    return true;
                }
            } else if self.exact_v6.binary_search(&ip).is_ok() {
                return true;
            }
        }

        for &(net, mask) in &self.subnet_v6 {
            if (ip & mask) == net {
                return true;
            }
        }

        false
    }

    #[inline(always)]
    pub fn matches_ip(&self, ip: ParsedIp) -> bool {
        match ip {
            ParsedIp::V4(bits) => self.matches_v4(bits),
            ParsedIp::V6(bits) => self.matches_v6(bits),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_v4() {
        let rules: Vec<(u32, u32)> = ["10.1.2.3/32", "10.1.0.0/16", "10.0.0.0/8", "192.168.1.0/24"]
            .into_iter()
            .map(|c| match IpNetwork::from_cidr(c).unwrap() {
                IpNetwork::V4 { net, mask } => (net, mask),
                _ => unreachable!(),
            })
            .collect();

        let compacted = compact_and_sort_v4(&rules);
        assert_eq!(compacted.len(), 2);
        assert_eq!(compacted[0].1.count_ones(), 8);
        assert_eq!(compacted[1].1.count_ones(), 24);
    }

    #[test]
    fn match_engine() {
        let cidrs = [
            "10.0.0.1",
            "172.16.0.0/12",
            "192.168.1.0/24",
            "192.168.2.0/24",
            "192.168.3.0/24",
            "192.168.4.0/24",
            "192.168.5.0/24",
            "192.168.6.0/24",
            "192.168.7.0/24",
            "192.168.8.0/24",
            "203.0.113.0/24",
            "2001:db8::1",
            "2001:db8:a00::/40",
        ]
        .into_iter()
        .map(|c| IpNetwork::from_cidr(c).unwrap())
        .collect::<Vec<_>>();

        let engine = IpFilterEngine::from_cidrs(&cidrs);
        assert_eq!(engine.exact_v4.len(), 1);
        assert_eq!(engine.subnet_v4_nets.len(), 10);
        assert_eq!(engine.exact_v6.len(), 1);
        assert_eq!(engine.subnet_v6.len(), 1);

        assert!(engine.matches_v4(0x0A00_0001));
        assert!(engine.matches_v4(0xCB00_712A));
        assert!(!engine.matches_v4(0x0808_0808));
        assert_eq!(
            match_cidr_v4(0xCB00_712A, &engine.subnet_v4_nets, &engine.subnet_v4_masks),
            match_cidr_v4_64(0xCB00_712A, &engine.subnet_v4_nets, &engine.subnet_v4_masks)
        );

        assert!(engine.matches_v6(0x2001_0DB8_0000_0000_0000_0000_0000_0001));
        assert!(engine.matches_v6(0x2001_0DB8_0A12_0000_0000_0000_0000_0001));
        assert!(!engine.matches_v6(0x2001_0DB9_0000_0000_0000_0000_0000_0001));
    }
}
