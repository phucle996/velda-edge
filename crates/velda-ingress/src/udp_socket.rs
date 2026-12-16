use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex};

use velda_core::lut::ip::is_v4_u128;
use velda_sock::{Result as SockResult, UdpSocket};
use velda_xdp::XdpTxHalf;
use velda_xdp::stack::frame::{ETH_IPV4_UDP_MAX_PAYLOAD, UdpIpv4FrameHeader};

const L2_TABLE_SIZE: usize = 4096;
const L2_TABLE_MASK: usize = L2_TABLE_SIZE - 1;

struct PeerMacSlot {
    seq: AtomicU32,
    peer_ip: AtomicU32,
    mac_packed: AtomicU64,
}

impl PeerMacSlot {
    const fn empty() -> Self {
        Self {
            seq: AtomicU32::new(0),
            peer_ip: AtomicU32::new(0),
            mac_packed: AtomicU64::new(0),
        }
    }
}

struct L2PeerTable {
    slots: Box<[PeerMacSlot]>,
}

impl L2PeerTable {
    fn new() -> Self {
        let mut v = Vec::with_capacity(L2_TABLE_SIZE);
        for _ in 0..L2_TABLE_SIZE {
            v.push(PeerMacSlot::empty());
        }
        Self {
            slots: v.into_boxed_slice(),
        }
    }

    #[inline(always)]
    fn slot_index(peer_ip: u32) -> usize {
        ((peer_ip.wrapping_mul(0x9E37_79B1)) >> 20) as usize & L2_TABLE_MASK
    }

    #[inline]
    fn record(&self, peer_ip: u32, peer_mac: [u8; 6]) {
        if peer_ip == 0 {
            return;
        }
        let packed = pack_mac(peer_mac);
        let slot = &self.slots[Self::slot_index(peer_ip)];
        if slot.peer_ip.load(Ordering::Relaxed) == peer_ip
            && slot.mac_packed.load(Ordering::Relaxed) == packed
            && (slot.seq.load(Ordering::Relaxed) & 1) == 0
        {
            return;
        }
        let s = slot.seq.load(Ordering::Relaxed);
        slot.seq.store(s.wrapping_add(1), Ordering::Release);
        slot.peer_ip.store(peer_ip, Ordering::Relaxed);
        slot.mac_packed.store(packed, Ordering::Relaxed);
        slot.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    #[inline]
    fn lookup(&self, peer_ip: u32) -> Option<[u8; 6]> {
        if peer_ip == 0 {
            return None;
        }
        let slot = &self.slots[Self::slot_index(peer_ip)];
        let s1 = slot.seq.load(Ordering::Acquire);
        if (s1 & 1) != 0 {
            return None;
        }
        let stored_ip = slot.peer_ip.load(Ordering::Relaxed);
        let packed = slot.mac_packed.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        let s2 = slot.seq.load(Ordering::Relaxed);
        if s1 != s2 || stored_ip != peer_ip || packed == 0 {
            return None;
        }
        Some(unpack_mac(packed))
    }
}

#[inline(always)]
fn pack_mac(mac: [u8; 6]) -> u64 {
    (mac[0] as u64)
        | ((mac[1] as u64) << 8)
        | ((mac[2] as u64) << 16)
        | ((mac[3] as u64) << 24)
        | ((mac[4] as u64) << 32)
        | ((mac[5] as u64) << 40)
}

#[inline(always)]
fn unpack_mac(packed: u64) -> [u8; 6] {
    [
        packed as u8,
        (packed >> 8) as u8,
        (packed >> 16) as u8,
        (packed >> 24) as u8,
        (packed >> 32) as u8,
        (packed >> 40) as u8,
    ]
}

#[repr(align(64))]
struct HotTxState {
    tx: Mutex<XdpTxHalf>,
    tx_fallback_pkts: AtomicU64,
}

struct XdpUdpTx {
    local_mac: AtomicU64,
    local_ip: AtomicU32,
    local_port_be: u16,
    worker_id: usize,
    peers: L2PeerTable,
    fallback: Arc<UdpSocket>,
    hot: HotTxState,
}

impl std::fmt::Debug for XdpUdpTx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tx_pkts = self.hot.tx.lock().map_or(0, |t| t.tx_pkts());
        f.debug_struct("XdpUdpTx")
            .field("worker_id", &self.worker_id)
            .field("local_port", &u16::from_be(self.local_port_be))
            .field("tx_pkts", &tx_pkts)
            .field(
                "tx_fallback_pkts",
                &self.hot.tx_fallback_pkts.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl XdpUdpTx {
    #[inline]
    fn resolve_header(&self, target_ip: u128, target_port_be: u16) -> Option<UdpIpv4FrameHeader> {
        if !is_v4_u128(target_ip) {
            return None;
        }
        let dst_ip_u32 = target_ip as u32;
        let dst_mac = self.peers.lookup(dst_ip_u32)?;
        let local_mac_packed = self.local_mac.load(Ordering::Acquire);
        let local_ip_u32 = self.local_ip.load(Ordering::Acquire);
        if local_mac_packed == 0 || local_ip_u32 == 0 {
            return None;
        }
        Some(UdpIpv4FrameHeader {
            src_mac: unpack_mac(local_mac_packed),
            dst_mac,
            src_ip: local_ip_u32.to_be_bytes(),
            dst_ip: dst_ip_u32.to_be_bytes(),
            src_port_be: self.local_port_be,
            dst_port_be: target_port_be,
            ip_id: 0,
        })
    }

    fn try_send_single(&self, buf: &[u8], target_ip: u128, target_port_be: u16) -> bool {
        if buf.len() > ETH_IPV4_UDP_MAX_PAYLOAD {
            return false;
        }
        let Some(hdr) = self.resolve_header(target_ip, target_port_be) else {
            return false;
        };
        let Ok(mut tx) = self.hot.tx.lock() else {
            return false;
        };
        if !tx.enqueue_udp_ipv4_frame(hdr, buf) {
            return false;
        }
        tx.flush_tx();
        true
    }

    fn try_send_gso(&self, buf: &[u8], seg: u16, target_ip: u128, target_port_be: u16) -> usize {
        let chunk_size = seg as usize;
        if chunk_size == 0 || chunk_size > ETH_IPV4_UDP_MAX_PAYLOAD {
            return 0;
        }
        let Some(hdr) = self.resolve_header(target_ip, target_port_be) else {
            return 0;
        };
        let Ok(mut tx) = self.hot.tx.lock() else {
            return 0;
        };
        let mut offset = 0usize;
        while offset < buf.len() {
            let end = (offset + chunk_size).min(buf.len());
            if !tx.enqueue_udp_ipv4_frame(hdr, &buf[offset..end]) {
                break;
            }
            offset = end;
        }
        if offset > 0 {
            tx.flush_tx();
        }
        offset
    }

    fn try_send_batch(&self, packets: &[(&[u8], u128, u16)]) -> usize {
        if packets.is_empty() {
            return 0;
        }
        let local_mac_packed = self.local_mac.load(Ordering::Acquire);
        let local_ip_u32 = self.local_ip.load(Ordering::Acquire);
        if local_mac_packed == 0 || local_ip_u32 == 0 {
            return 0;
        }
        let src_mac = unpack_mac(local_mac_packed);
        let src_ip = local_ip_u32.to_be_bytes();

        let Ok(mut tx) = self.hot.tx.lock() else {
            return 0;
        };
        let mut sent = 0usize;
        for &(buf, target_ip, target_port_be) in packets {
            if buf.len() > ETH_IPV4_UDP_MAX_PAYLOAD || !is_v4_u128(target_ip) {
                break;
            }
            let dst_ip_u32 = target_ip as u32;
            let Some(dst_mac) = self.peers.lookup(dst_ip_u32) else {
                break;
            };
            let hdr = UdpIpv4FrameHeader {
                src_mac,
                dst_mac,
                src_ip,
                dst_ip: dst_ip_u32.to_be_bytes(),
                src_port_be: self.local_port_be,
                dst_port_be: target_port_be,
                ip_id: 0,
            };
            if !tx.enqueue_udp_ipv4_frame(hdr, buf) {
                break;
            }
            sent += 1;
        }
        if sent > 0 {
            tx.flush_tx();
        }
        sent
    }
}

#[derive(Debug)]
enum UdpSocketInner {
    Sock(Arc<UdpSocket>),
    Xdp(Box<XdpUdpTx>),
}

#[derive(Debug)]
pub struct IngressUdpSocket {
    inner: UdpSocketInner,
}

impl IngressUdpSocket {
    pub(crate) fn from_sock(sock: Arc<UdpSocket>) -> Self {
        Self {
            inner: UdpSocketInner::Sock(sock),
        }
    }

    pub(crate) fn from_xdp(
        tx_half: XdpTxHalf,
        local_port_be: u16,
        worker_id: usize,
        fallback: Arc<UdpSocket>,
    ) -> Self {
        Self {
            inner: UdpSocketInner::Xdp(Box::new(XdpUdpTx {
                local_mac: AtomicU64::new(0),
                local_ip: AtomicU32::new(0),
                local_port_be,
                worker_id,
                peers: L2PeerTable::new(),
                fallback,
                hot: HotTxState {
                    tx: Mutex::new(tx_half),
                    tx_fallback_pkts: AtomicU64::new(0),
                },
            })),
        }
    }

    #[inline]
    pub(crate) fn record_rx_l2(
        &self,
        peer_ipv4: u32,
        peer_mac: [u8; 6],
        local_ipv4: u32,
        local_mac: [u8; 6],
    ) {
        let UdpSocketInner::Xdp(x) = &self.inner else {
            return;
        };
        x.peers.record(peer_ipv4, peer_mac);
        let packed_local = pack_mac(local_mac);
        if x.local_mac.load(Ordering::Relaxed) != packed_local {
            x.local_mac.store(packed_local, Ordering::Release);
        }
        if local_ipv4 != 0 && x.local_ip.load(Ordering::Relaxed) != local_ipv4 {
            x.local_ip.store(local_ipv4, Ordering::Release);
        }
    }

    pub(crate) fn xdp_tx_stats(&self) -> (u64, u64) {
        match &self.inner {
            UdpSocketInner::Xdp(x) => (
                x.hot.tx.lock().map_or(0, |t| t.tx_pkts()),
                x.hot.tx_fallback_pkts.load(Ordering::Relaxed),
            ),
            UdpSocketInner::Sock(_) => (0, 0),
        }
    }

    #[inline]
    pub fn worker_id(&self) -> usize {
        match &self.inner {
            UdpSocketInner::Sock(s) => s.worker_id,
            UdpSocketInner::Xdp(x) => x.worker_id,
        }
    }

    pub async fn send_to(
        &self,
        buf: &[u8],
        target_ip: u128,
        target_port_be: u16,
    ) -> SockResult<usize> {
        match &self.inner {
            UdpSocketInner::Sock(s) => s.send_to(buf, target_ip, target_port_be).await,
            UdpSocketInner::Xdp(x) => {
                if x.try_send_single(buf, target_ip, target_port_be) {
                    return Ok(buf.len());
                }
                x.hot.tx_fallback_pkts.fetch_add(1, Ordering::Relaxed);
                x.fallback.send_to(buf, target_ip, target_port_be).await
            }
        }
    }

    pub fn try_send_gso_aware(
        &self,
        buf: &[u8],
        segment_size: Option<u16>,
        target_ip: u128,
        target_port_be: u16,
    ) -> Option<SockResult<usize>> {
        match &self.inner {
            UdpSocketInner::Sock(s) => {
                s.try_send_gso_aware(buf, segment_size, target_ip, target_port_be)
            }
            UdpSocketInner::Xdp(x) => {
                if let Some(seg) = segment_size.filter(|&seg| seg > 0 && buf.len() > seg as usize) {
                    let sent = x.try_send_gso(buf, seg, target_ip, target_port_be);
                    if sent == buf.len() {
                        return Some(Ok(buf.len()));
                    }
                    x.hot.tx_fallback_pkts.fetch_add(1, Ordering::Relaxed);
                    return x.fallback.try_send_gso_aware(
                        &buf[sent..],
                        Some(seg),
                        target_ip,
                        target_port_be,
                    );
                }
                if x.try_send_single(buf, target_ip, target_port_be) {
                    return Some(Ok(buf.len()));
                }
                x.hot.tx_fallback_pkts.fetch_add(1, Ordering::Relaxed);
                x.fallback
                    .try_send_gso_aware(buf, segment_size, target_ip, target_port_be)
            }
        }
    }

    pub async fn send_gso_aware(
        &self,
        buf: &[u8],
        segment_size: Option<u16>,
        target_ip: u128,
        target_port_be: u16,
    ) -> SockResult<usize> {
        match &self.inner {
            UdpSocketInner::Sock(s) => {
                s.send_gso_aware(buf, segment_size, target_ip, target_port_be)
                    .await
            }
            UdpSocketInner::Xdp(x) => {
                if let Some(seg) = segment_size.filter(|&seg| seg > 0 && buf.len() > seg as usize) {
                    let sent = x.try_send_gso(buf, seg, target_ip, target_port_be);
                    if sent == buf.len() {
                        return Ok(buf.len());
                    }
                    x.hot.tx_fallback_pkts.fetch_add(1, Ordering::Relaxed);
                    return x
                        .fallback
                        .send_gso_aware(&buf[sent..], Some(seg), target_ip, target_port_be)
                        .await;
                }
                if x.try_send_single(buf, target_ip, target_port_be) {
                    return Ok(buf.len());
                }
                x.hot.tx_fallback_pkts.fetch_add(1, Ordering::Relaxed);
                x.fallback
                    .send_gso_aware(buf, segment_size, target_ip, target_port_be)
                    .await
            }
        }
    }

    pub fn try_send_batch(&self, packets: &[(&[u8], u128, u16)]) -> usize {
        match &self.inner {
            UdpSocketInner::Sock(s) => s.try_send_batch(packets),
            UdpSocketInner::Xdp(x) => {
                let xdp_sent = x.try_send_batch(packets);
                if xdp_sent == packets.len() {
                    return xdp_sent;
                }
                let fb_sent = x.fallback.try_send_batch(&packets[xdp_sent..]);
                if fb_sent > 0 {
                    x.hot
                        .tx_fallback_pkts
                        .fetch_add(fb_sent as u64, Ordering::Relaxed);
                }
                xdp_sent + fb_sent
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_mac_table() {
        let table = L2PeerTable::new();
        let ip = u32::from_be_bytes([192, 168, 122, 20]);
        let mac = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
        assert_eq!(table.lookup(ip), None);
        table.record(ip, mac);
        assert_eq!(table.lookup(ip), Some(mac));
        let mac2 = [0x52, 0x54, 0x00, 0xAB, 0xCD, 0xEF];
        table.record(ip, mac2);
        assert_eq!(table.lookup(ip), Some(mac2));
        assert_eq!(table.lookup(0), None);
    }
}
