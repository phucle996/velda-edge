use crate::error::{Result, XdpError};
use std::net::{Ipv4Addr, Ipv6Addr};

pub const ETHER_TYPE_IPV4: u16 = 0x0800;
pub const ETHER_TYPE_ARP: u16 = 0x0806;
pub const ETHER_TYPE_8021Q: u16 = 0x8100;
pub const ETHER_TYPE_IPV6: u16 = 0x86DD;

pub const IP_PROTO_TCP: u8 = 6;
pub const IP_PROTO_UDP: u8 = 17;
pub const ETH_IPV4_UDP_HEADER_LEN: usize = 42;
pub const ETH_IPV4_UDP_MAX_PAYLOAD: usize = 1472;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EthernetFrame {
    pub dst_mac: [u8; 6],
    pub src_mac: [u8; 6],
    pub ether_type: u16,
    pub header_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Header {
    pub src_ip: Ipv4Addr,
    pub dst_ip: Ipv4Addr,
    pub protocol: u8,
    pub total_len: u16,
    pub header_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv6Header {
    pub src_ip: Ipv6Addr,
    pub dst_ip: Ipv6Addr,
    pub next_header: u8,
    pub payload_len: u16,
    pub header_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum L3Packet<'a> {
    Ipv4 {
        header: Ipv4Header,
        payload: &'a [u8],
    },
    Ipv6 {
        header: Ipv6Header,
        payload: &'a [u8],
    },
    Arp,
    Other(u16),
}

pub fn parse_ethernet_frame(data: &[u8]) -> Result<(EthernetFrame, &[u8])> {
    if data.len() < 14 {
        return Err(XdpError::PacketTruncated {
            protocol: "Ethernet",
            len: data.len(),
            min_expected: 14,
        });
    }

    let mut dst_mac = [0u8; 6];
    let mut src_mac = [0u8; 6];
    dst_mac.copy_from_slice(&data[0..6]);
    src_mac.copy_from_slice(&data[6..12]);

    let mut ether_type = u16::from_be_bytes([data[12], data[13]]);
    let mut header_len = 14;

    if ether_type == ETHER_TYPE_8021Q {
        if data.len() < 18 {
            return Err(XdpError::PacketTruncated {
                protocol: "Ethernet (802.1Q)",
                len: data.len(),
                min_expected: 18,
            });
        }
        ether_type = u16::from_be_bytes([data[16], data[17]]);
        header_len = 18;
    }

    let frame = EthernetFrame {
        dst_mac,
        src_mac,
        ether_type,
        header_len,
    };

    Ok((frame, &data[header_len..]))
}

pub fn parse_ipv4_header(data: &[u8]) -> Result<(Ipv4Header, &[u8])> {
    if data.len() < 20 {
        return Err(XdpError::PacketTruncated {
            protocol: "IPv4",
            len: data.len(),
            min_expected: 20,
        });
    }

    let version_ihl = data[0];
    if (version_ihl >> 4) != 4 {
        return Err(XdpError::ChecksumMismatch {
            protocol: "IPv4 (Version is not 4)",
        });
    }

    let header_len = ((version_ihl & 0x0F) as usize) * 4;
    if header_len < 20 || data.len() < header_len {
        return Err(XdpError::PacketTruncated {
            protocol: "IPv4 Header",
            len: data.len(),
            min_expected: header_len,
        });
    }

    let total_len = u16::from_be_bytes([data[2], data[3]]);
    let header = Ipv4Header {
        src_ip: Ipv4Addr::new(data[12], data[13], data[14], data[15]),
        dst_ip: Ipv4Addr::new(data[16], data[17], data[18], data[19]),
        protocol: data[9],
        total_len,
        header_len,
    };

    let payload_len = (total_len as usize)
        .saturating_sub(header_len)
        .min(data.len() - header_len);
    Ok((header, &data[header_len..header_len + payload_len]))
}

pub fn parse_ipv6_header(data: &[u8]) -> Result<(Ipv6Header, &[u8])> {
    if data.len() < 40 {
        return Err(XdpError::PacketTruncated {
            protocol: "IPv6",
            len: data.len(),
            min_expected: 40,
        });
    }

    if (data[0] >> 4) != 6 {
        return Err(XdpError::ChecksumMismatch {
            protocol: "IPv6 (Version is not 6)",
        });
    }

    let payload_len = u16::from_be_bytes([data[4], data[5]]);
    let mut src_bytes = [0u8; 16];
    let mut dst_bytes = [0u8; 16];
    src_bytes.copy_from_slice(&data[8..24]);
    dst_bytes.copy_from_slice(&data[24..40]);

    let header = Ipv6Header {
        src_ip: Ipv6Addr::from(src_bytes),
        dst_ip: Ipv6Addr::from(dst_bytes),
        next_header: data[6],
        payload_len,
        header_len: 40,
    };

    let payload_slice_len = (payload_len as usize).min(data.len() - 40);
    Ok((header, &data[40..40 + payload_slice_len]))
}

pub fn parse_l3_packet<'a>(ether_type: u16, data: &'a [u8]) -> Result<L3Packet<'a>> {
    match ether_type {
        ETHER_TYPE_IPV4 => {
            let (header, payload) = parse_ipv4_header(data)?;
            Ok(L3Packet::Ipv4 { header, payload })
        }
        ETHER_TYPE_IPV6 => {
            let (header, payload) = parse_ipv6_header(data)?;
            Ok(L3Packet::Ipv6 { header, payload })
        }
        ETHER_TYPE_ARP => Ok(L3Packet::Arp),
        other => Ok(L3Packet::Other(other)),
    }
}

#[inline(always)]
fn finalize_checksum(mut sum: u64) -> u16 {
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[target_feature(enable = "avx2")]
unsafe fn checksum_avx2_256_inner(data: &[u8]) -> u16 {
    use std::arch::x86_64::*;
    let len = data.len();
    let mut offset = 0;

    let bswap_mask = _mm256_setr_epi8(
        1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14, 1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10,
        13, 12, 15, 14,
    );
    let zero = _mm256_setzero_si256();
    let mut acc = _mm256_setzero_si256();

    while offset + 32 <= len {
        // SAFETY: `offset + 32 <= data.len()` guarantees 32 readable bytes for unaligned load.
        unsafe {
            let v = _mm256_loadu_si256(data.as_ptr().add(offset) as *const __m256i);
            let v_be = _mm256_shuffle_epi8(v, bswap_mask);
            let lo = _mm256_unpacklo_epi16(v_be, zero);
            let hi = _mm256_unpackhi_epi16(v_be, zero);
            acc = _mm256_add_epi32(acc, lo);
            acc = _mm256_add_epi32(acc, hi);
        }
        offset += 32;
    }

    let mut lanes = [0u32; 8];
    // SAFETY: `lanes` is 32 writable bytes for unaligned store.
    unsafe {
        _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, acc);
    }
    let mut sum: u64 = lanes.iter().map(|&x| x as u64).sum();

    while offset + 2 <= len {
        let word = u16::from_be_bytes([data[offset], data[offset + 1]]);
        sum = sum.wrapping_add(word as u64);
        offset += 2;
    }
    if offset < len {
        sum = sum.wrapping_add((data[offset] as u64) << 8);
    }

    finalize_checksum(sum)
}

#[cfg(target_arch = "x86_64")]
fn checksum_avx2_256(data: &[u8]) -> u16 {
    #[cfg(target_feature = "avx2")]
    {
        // SAFETY: `avx2` is enabled at compile time via `cfg(target_feature = "avx2")`.
        unsafe { checksum_avx2_256_inner(data) }
    }
    #[cfg(not(target_feature = "avx2"))]
    {
        checksum_sse2_128(data)
    }
}

#[cfg(all(target_arch = "x86_64", any(test, not(target_feature = "avx2"))))]
#[target_feature(enable = "sse2")]
unsafe fn checksum_sse2_128_inner(data: &[u8]) -> u16 {
    use std::arch::x86_64::*;
    let len = data.len();
    let mut offset = 0;
    let zero = _mm_setzero_si128();
    let mut acc = _mm_setzero_si128();

    while offset + 16 <= len {
        // SAFETY: `offset + 16 <= data.len()` guarantees 16 readable bytes for unaligned load.
        unsafe {
            let v = _mm_loadu_si128(data.as_ptr().add(offset) as *const __m128i);
            let evens = _mm_and_si128(v, _mm_set1_epi16(0x00FF));
            let odds = _mm_srli_epi16(v, 8);
            let v_be = _mm_or_si128(_mm_slli_epi16(evens, 8), odds);

            let lo = _mm_unpacklo_epi16(v_be, zero);
            let hi = _mm_unpackhi_epi16(v_be, zero);
            acc = _mm_add_epi32(acc, lo);
            acc = _mm_add_epi32(acc, hi);
        }
        offset += 16;
    }

    let mut lanes = [0u32; 4];
    // SAFETY: `lanes` is 16 writable bytes for unaligned store.
    unsafe {
        _mm_storeu_si128(lanes.as_mut_ptr() as *mut __m128i, acc);
    }
    let mut sum: u64 = lanes.iter().map(|&x| x as u64).sum();

    while offset + 2 <= len {
        let word = u16::from_be_bytes([data[offset], data[offset + 1]]);
        sum = sum.wrapping_add(word as u64);
        offset += 2;
    }
    if offset < len {
        sum = sum.wrapping_add((data[offset] as u64) << 8);
    }

    finalize_checksum(sum)
}

#[cfg(all(target_arch = "x86_64", any(test, not(target_feature = "avx2"))))]
fn checksum_sse2_128(data: &[u8]) -> u16 {
    // SAFETY: SSE2 is architecturally mandatory on x86_64.
    unsafe { checksum_sse2_128_inner(data) }
}

#[cfg(target_arch = "aarch64")]
fn checksum_neon_128(data: &[u8]) -> u16 {
    use core::arch::aarch64::*;
    let len = data.len();
    let mut offset = 0;
    // SAFETY: NEON is architecturally mandatory on aarch64.
    let mut acc = unsafe { vdupq_n_u32(0) };

    while offset + 16 <= len {
        // SAFETY: `offset + 16 <= data.len()` guarantees 16 readable bytes.
        unsafe {
            let v = vld1q_u8(data.as_ptr().add(offset));
            let v_be = vrev16q_u8(v);
            let v16 = vreinterpretq_u16_u8(v_be);
            let lo = vmovl_u16(vget_low_u16(v16));
            let hi = vmovl_u16(vget_high_u16(v16));
            acc = vaddq_u32(acc, vaddq_u32(lo, hi));
        }
        offset += 16;
    }

    let mut lanes = [0u32; 4];
    // SAFETY: `lanes` is 16 writable bytes.
    unsafe {
        vst1q_u32(lanes.as_mut_ptr(), acc);
    }
    let mut sum: u64 = lanes.iter().map(|&x| x as u64).sum();

    while offset + 2 <= len {
        let word = u16::from_be_bytes([data[offset], data[offset + 1]]);
        sum = sum.wrapping_add(word as u64);
        offset += 2;
    }
    if offset < len {
        sum = sum.wrapping_add((data[offset] as u64) << 8);
    }

    finalize_checksum(sum)
}

#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
fn checksum_swar_64(data: &[u8]) -> u16 {
    let len = data.len();
    let mut offset = 0;
    let mut sum: u64 = 0;

    while offset + 8 <= len {
        let chunk: [u8; 8] = data[offset..offset + 8].try_into().unwrap();
        let w = u64::from_be_bytes(chunk);
        let (new_sum, overflow) = sum.overflowing_add(w);
        sum = new_sum.wrapping_add(overflow as u64);
        offset += 8;
    }

    while offset + 2 <= len {
        let word = u16::from_be_bytes([data[offset], data[offset + 1]]);
        let (new_sum, overflow) = sum.overflowing_add(word as u64);
        sum = new_sum.wrapping_add(overflow as u64);
        offset += 2;
    }

    if offset < len {
        let word = (data[offset] as u64) << 8;
        let (new_sum, overflow) = sum.overflowing_add(word);
        sum = new_sum.wrapping_add(overflow as u64);
    }

    finalize_checksum(sum)
}

#[inline]
pub fn compute_internet_checksum(data: &[u8]) -> u16 {
    #[cfg(target_arch = "x86_64")]
    {
        checksum_avx2_256(data)
    }
    #[cfg(target_arch = "aarch64")]
    {
        checksum_neon_128(data)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        checksum_swar_64(data)
    }
}

#[inline]
pub fn compute_udp_ipv4_checksum(src_ip: [u8; 4], dst_ip: [u8; 4], udp_segment: &[u8]) -> u16 {
    let udp_len = udp_segment.len() as u16;
    let mut sum: u64 = 0;
    sum += u16::from_be_bytes([src_ip[0], src_ip[1]]) as u64;
    sum += u16::from_be_bytes([src_ip[2], src_ip[3]]) as u64;
    sum += u16::from_be_bytes([dst_ip[0], dst_ip[1]]) as u64;
    sum += u16::from_be_bytes([dst_ip[2], dst_ip[3]]) as u64;
    sum += IP_PROTO_UDP as u64;
    sum += udp_len as u64;
    let data_sum = !compute_internet_checksum(udp_segment) as u64;
    sum += data_sum;
    let csum = finalize_checksum(sum);
    if csum == 0 { 0xFFFF } else { csum }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpIpv4FrameHeader {
    pub src_mac: [u8; 6],
    pub dst_mac: [u8; 6],
    pub src_ip: [u8; 4],
    pub dst_ip: [u8; 4],
    pub src_port_be: u16,
    pub dst_port_be: u16,
    pub ip_id: u16,
}

#[inline]
pub fn encode_eth_ipv4_udp_frame(
    dst: &mut [u8],
    hdr: &UdpIpv4FrameHeader,
    payload: &[u8],
) -> Option<usize> {
    if payload.len() > ETH_IPV4_UDP_MAX_PAYLOAD {
        return None;
    }
    let total_frame_len = ETH_IPV4_UDP_HEADER_LEN + payload.len();
    if total_frame_len > dst.len() {
        return None;
    }

    dst[0..6].copy_from_slice(&hdr.dst_mac);
    dst[6..12].copy_from_slice(&hdr.src_mac);
    dst[12..14].copy_from_slice(&ETHER_TYPE_IPV4.to_be_bytes());

    let ip_total_len = (28 + payload.len()) as u16;
    dst[14] = 0x45;
    dst[15] = 0x00;
    dst[16..18].copy_from_slice(&ip_total_len.to_be_bytes());
    dst[18..20].copy_from_slice(&hdr.ip_id.to_be_bytes());
    dst[20..22].copy_from_slice(&0x4000u16.to_be_bytes());
    dst[22] = 64;
    dst[23] = IP_PROTO_UDP;
    dst[24..26].copy_from_slice(&[0, 0]);
    dst[26..30].copy_from_slice(&hdr.src_ip);
    dst[30..34].copy_from_slice(&hdr.dst_ip);
    let ip_csum = compute_internet_checksum(&dst[14..34]);
    dst[24..26].copy_from_slice(&ip_csum.to_be_bytes());

    let udp_len = (8 + payload.len()) as u16;
    dst[34..36].copy_from_slice(&hdr.src_port_be.to_ne_bytes());
    dst[36..38].copy_from_slice(&hdr.dst_port_be.to_ne_bytes());
    dst[38..40].copy_from_slice(&udp_len.to_be_bytes());
    dst[40..42].copy_from_slice(&[0, 0]);
    dst[42..total_frame_len].copy_from_slice(payload);

    let udp_csum = compute_udp_ipv4_checksum(hdr.src_ip, hdr.dst_ip, &dst[34..total_frame_len]);
    dst[40..42].copy_from_slice(&udp_csum.to_be_bytes());

    Some(total_frame_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_eth_ipv4() {
        let mut packet = vec![0u8; 34];
        packet[0..6].copy_from_slice(&[0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
        packet[6..12].copy_from_slice(&[0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB]);
        packet[12..14].copy_from_slice(&[0x08, 0x00]);
        packet[14] = 0x45;
        packet[16..18].copy_from_slice(&[0x00, 0x14]);
        packet[23] = 6;
        packet[26..30].copy_from_slice(&[192, 168, 1, 10]);
        packet[30..34].copy_from_slice(&[10, 0, 0, 1]);

        let (eth, eth_payload) = parse_ethernet_frame(&packet).unwrap();
        assert_eq!(eth.ether_type, ETHER_TYPE_IPV4);
        assert_eq!(eth.header_len, 14);

        match parse_l3_packet(eth.ether_type, eth_payload).unwrap() {
            L3Packet::Ipv4 { header, payload } => {
                assert_eq!(header.protocol, IP_PROTO_TCP);
                assert_eq!(header.src_ip, Ipv4Addr::new(192, 168, 1, 10));
                assert_eq!(header.dst_ip, Ipv4Addr::new(10, 0, 0, 1));
                assert!(payload.is_empty());
            }
            _ => panic!("expected IPv4 packet"),
        }
    }

    #[test]
    fn checksum_tiers_and_verify() {
        let mut ip_header = [
            0x45, 0x00, 0x00, 0x14, 0x00, 0x00, 0x40, 0x00, 0x40, 0x06, 0x00, 0x00, 192, 168, 1, 1,
            192, 168, 1, 2,
        ];
        let csum = compute_internet_checksum(&ip_header);
        assert_ne!(csum, 0);
        ip_header[10..12].copy_from_slice(&csum.to_be_bytes());
        assert_eq!(compute_internet_checksum(&ip_header), 0);

        let mut lcg: u64 = 0xDEADBEEFCAFEBABE;
        for len in [0, 1, 2, 3, 15, 16, 17, 31, 32, 33, 64, 127, 1500] {
            let mut data = vec![0u8; len];
            for byte in &mut data {
                lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1);
                *byte = (lcg >> 33) as u8;
            }
            let s64 = checksum_swar_64(&data);
            #[cfg(target_arch = "x86_64")]
            {
                assert_eq!(s64, checksum_sse2_128(&data));
                assert_eq!(s64, checksum_avx2_256(&data));
            }
            #[cfg(target_arch = "aarch64")]
            assert_eq!(s64, checksum_neon_128(&data));
            assert_eq!(s64, compute_internet_checksum(&data));
        }
    }

    #[test]
    fn encode_udp_frame() {
        let mut buf = [0u8; 128];
        let payload = b"velda-afxdp-tx-reply";
        let hdr = UdpIpv4FrameHeader {
            src_mac: [0x02, 0x00, 0x00, 0x00, 0x00, 0x01],
            dst_mac: [0x02, 0x00, 0x00, 0x00, 0x00, 0x02],
            src_ip: [192, 168, 122, 10],
            dst_ip: [192, 168, 122, 20],
            src_port_be: 9090u16.to_be(),
            dst_port_be: 54321u16.to_be(),
            ip_id: 0x1234,
        };
        let len = encode_eth_ipv4_udp_frame(&mut buf, &hdr, payload).unwrap();
        assert_eq!(len, ETH_IPV4_UDP_HEADER_LEN + payload.len());
        assert_eq!(compute_internet_checksum(&buf[14..34]), 0);

        let (eth, l3) = parse_ethernet_frame(&buf[..len]).unwrap();
        assert_eq!(eth.dst_mac, [0x02, 0x00, 0x00, 0x00, 0x00, 0x02]);
        assert_eq!(eth.src_mac, [0x02, 0x00, 0x00, 0x00, 0x00, 0x01]);
        let (ip, l4) = parse_ipv4_header(l3).unwrap();
        assert_eq!(ip.src_ip, Ipv4Addr::new(192, 168, 122, 10));
        assert_eq!(ip.dst_ip, Ipv4Addr::new(192, 168, 122, 20));
        assert_eq!(ip.protocol, IP_PROTO_UDP);
        let (udp, body) = crate::stack::udp::parse_udp_header(l4).unwrap();
        assert_eq!(udp.src_port, 9090);
        assert_eq!(udp.dst_port, 54321);
        assert_eq!(body, payload);
        let mut verify_sum: u64 = 0;
        for pair in [
            u16::from_be_bytes([192, 168]),
            u16::from_be_bytes([122, 10]),
            u16::from_be_bytes([192, 168]),
            u16::from_be_bytes([122, 20]),
            IP_PROTO_UDP as u16,
            (8 + payload.len()) as u16,
        ] {
            verify_sum += pair as u64;
        }
        verify_sum += !compute_internet_checksum(&buf[34..len]) as u64;
        assert_eq!(finalize_checksum(verify_sum), 0);
    }
}
