use rustc_hash::FxHashMap;

use crate::error::{Result, XdpError};

pub const TCP_FLAG_FIN: u8 = 1 << 0;
pub const TCP_FLAG_SYN: u8 = 1 << 1;
pub const TCP_FLAG_RST: u8 = 1 << 2;
pub const TCP_FLAG_PSH: u8 = 1 << 3;
pub const TCP_FLAG_ACK: u8 = 1 << 4;
pub const TCP_FLAG_URG: u8 = 1 << 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TcpState {
    #[default]
    Listen,
    SynReceived,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    Closed,
}

impl TcpState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Listen => "LISTEN",
            Self::SynReceived => "SYN_RECEIVED",
            Self::Established => "ESTABLISHED",
            Self::FinWait1 => "FIN_WAIT_1",
            Self::FinWait2 => "FIN_WAIT_2",
            Self::CloseWait => "CLOSE_WAIT",
            Self::Closing => "CLOSING",
            Self::LastAck => "LAST_ACK",
            Self::TimeWait => "TIME_WAIT",
            Self::Closed => "CLOSED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpHeader {
    pub src_port: u16,
    pub dst_port: u16,
    pub seq_num: u32,
    pub ack_num: u32,
    pub data_offset: usize,
    pub flags: u8,
    pub window_size: u16,
    pub checksum: u16,
}

impl TcpHeader {
    #[inline]
    pub fn is_syn(&self) -> bool {
        (self.flags & TCP_FLAG_SYN) != 0
    }

    #[inline]
    pub fn is_ack(&self) -> bool {
        (self.flags & TCP_FLAG_ACK) != 0
    }

    #[inline]
    pub fn is_fin(&self) -> bool {
        (self.flags & TCP_FLAG_FIN) != 0
    }

    #[inline]
    pub fn is_rst(&self) -> bool {
        (self.flags & TCP_FLAG_RST) != 0
    }

    #[inline]
    pub fn is_psh(&self) -> bool {
        (self.flags & TCP_FLAG_PSH) != 0
    }
}

pub struct TcpSegment<'a> {
    pub header: TcpHeader,
    pub payload: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpConnectionKey {
    pub client_ip: u128,
    pub server_ip: u128,
    pub client_port_be: u16,
    pub server_port_be: u16,
}

impl TcpConnectionKey {
    #[inline]
    pub const fn new(
        client_ip: u128,
        client_port_be: u16,
        server_ip: u128,
        server_port_be: u16,
    ) -> Self {
        Self {
            client_ip,
            server_ip,
            client_port_be,
            server_port_be,
        }
    }
}

impl std::hash::Hash for TcpConnectionKey {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u128(self.client_ip);
        state.write_u128(self.server_ip);
        let ports = (self.client_port_be as u32) | ((self.server_port_be as u32) << 16);
        state.write_u32(ports);
    }
}

#[derive(Debug)]
pub struct TcpConnection {
    pub key: TcpConnectionKey,
    pub state: TcpState,
    pub snd_nxt: u32,
    pub snd_una: u32,
    pub rcv_nxt: u32,
    pub rcv_wnd: u16,
    pub snd_wnd: u16,
    pub rx_stream: Vec<u8>,
}

impl TcpConnection {
    pub fn new(key: TcpConnectionKey) -> Self {
        Self {
            key,
            state: TcpState::Listen,
            snd_nxt: 1000,
            snd_una: 1000,
            rcv_nxt: 0,
            rcv_wnd: 65535,
            snd_wnd: 65535,
            rx_stream: Vec::with_capacity(8192),
        }
    }

    pub fn handle_segment(&mut self, seg: &TcpSegment) -> Result<Option<u8>> {
        if seg.header.is_rst() {
            self.state = TcpState::Closed;
            return Err(XdpError::ConnectionReset(format!(
                "Received RST on connection {:?}",
                self.key
            )));
        }

        match self.state {
            TcpState::Listen if seg.header.is_syn() => {
                self.rcv_nxt = seg.header.seq_num.wrapping_add(1);
                self.state = TcpState::SynReceived;
                self.snd_nxt = self.snd_nxt.wrapping_add(1);
                Ok(Some(TCP_FLAG_SYN | TCP_FLAG_ACK))
            }
            TcpState::SynReceived if seg.header.is_ack() && seg.header.ack_num == self.snd_nxt => {
                self.state = TcpState::Established;
                self.snd_una = seg.header.ack_num;
                Ok(None)
            }
            TcpState::Established => {
                let mut response_flags = None;

                if !seg.payload.is_empty() && seg.header.seq_num == self.rcv_nxt {
                    self.rx_stream.extend_from_slice(seg.payload);
                    self.rcv_nxt = self.rcv_nxt.wrapping_add(seg.payload.len() as u32);
                    response_flags = Some(TCP_FLAG_ACK);
                }

                if seg.header.is_fin() {
                    self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
                    self.state = TcpState::CloseWait;
                    response_flags = Some(TCP_FLAG_ACK);
                }

                Ok(response_flags)
            }
            TcpState::FinWait1 if seg.header.is_ack() => {
                self.state = TcpState::FinWait2;
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    pub fn drain_rx_stream(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.rx_stream)
    }
}

pub struct TcpConnectionTable {
    connections: FxHashMap<TcpConnectionKey, TcpConnection>,
}

impl Default for TcpConnectionTable {
    fn default() -> Self {
        Self::new()
    }
}

impl TcpConnectionTable {
    pub fn new() -> Self {
        Self {
            connections: FxHashMap::with_capacity_and_hasher(1024, Default::default()),
        }
    }

    pub fn get_or_create(&mut self, key: TcpConnectionKey) -> &mut TcpConnection {
        self.connections
            .entry(key)
            .or_insert_with(|| TcpConnection::new(key))
    }

    pub fn get_mut(&mut self, key: &TcpConnectionKey) -> Option<&mut TcpConnection> {
        self.connections.get_mut(key)
    }

    pub fn remove(&mut self, key: &TcpConnectionKey) -> Option<TcpConnection> {
        self.connections.remove(key)
    }

    #[inline]
    pub fn active_connections(&self) -> usize {
        self.connections.len()
    }
}

pub fn parse_tcp_header(data: &[u8]) -> Result<(TcpHeader, &[u8])> {
    if data.len() < 20 {
        return Err(XdpError::PacketTruncated {
            protocol: "TCP",
            len: data.len(),
            min_expected: 20,
        });
    }

    let data_offset = ((data[12] >> 4) as usize) * 4;
    if data_offset < 20 || data.len() < data_offset {
        return Err(XdpError::PacketTruncated {
            protocol: "TCP Header",
            len: data.len(),
            min_expected: data_offset,
        });
    }

    let header = TcpHeader {
        src_port: u16::from_be_bytes([data[0], data[1]]),
        dst_port: u16::from_be_bytes([data[2], data[3]]),
        seq_num: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
        ack_num: u32::from_be_bytes([data[8], data[9], data[10], data[11]]),
        data_offset,
        flags: data[13],
        window_size: u16::from_be_bytes([data[14], data[15]]),
        checksum: u16::from_be_bytes([data[16], data[17]]),
    };

    Ok((header, &data[data_offset..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn v4(a: u8, b: u8, c: u8, d: u8) -> u128 {
        0x0000_FFFF_0000_0000_u128 | (u32::from_be_bytes([a, b, c, d]) as u128)
    }

    #[test]
    fn tcp_handshake_and_data() {
        let key = TcpConnectionKey::new(
            v4(192, 168, 1, 100),
            54321u16.to_be(),
            v4(10, 0, 0, 1),
            8080u16.to_be(),
        );

        let mut table = TcpConnectionTable::new();
        let conn = table.get_or_create(key);
        assert_eq!(conn.state, TcpState::Listen);

        let syn_seg = TcpSegment {
            header: TcpHeader {
                src_port: 54321,
                dst_port: 8080,
                seq_num: 5000,
                ack_num: 0,
                data_offset: 20,
                flags: TCP_FLAG_SYN,
                window_size: 65535,
                checksum: 0,
            },
            payload: &[],
        };
        assert_eq!(
            conn.handle_segment(&syn_seg).unwrap(),
            Some(TCP_FLAG_SYN | TCP_FLAG_ACK)
        );
        assert_eq!(conn.state, TcpState::SynReceived);
        assert_eq!(conn.rcv_nxt, 5001);

        let ack_seg = TcpSegment {
            header: TcpHeader {
                src_port: 54321,
                dst_port: 8080,
                seq_num: 5001,
                ack_num: conn.snd_nxt,
                data_offset: 20,
                flags: TCP_FLAG_ACK,
                window_size: 65535,
                checksum: 0,
            },
            payload: &[],
        };
        assert_eq!(conn.handle_segment(&ack_seg).unwrap(), None);
        assert_eq!(conn.state, TcpState::Established);

        let http_payload = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let data_seg = TcpSegment {
            header: TcpHeader {
                src_port: 54321,
                dst_port: 8080,
                seq_num: 5001,
                ack_num: conn.snd_nxt,
                data_offset: 20,
                flags: TCP_FLAG_PSH | TCP_FLAG_ACK,
                window_size: 65535,
                checksum: 0,
            },
            payload: http_payload,
        };
        assert_eq!(conn.handle_segment(&data_seg).unwrap(), Some(TCP_FLAG_ACK));
        assert_eq!(conn.rcv_nxt, 5001 + http_payload.len() as u32);
        assert_eq!(conn.drain_rx_stream(), http_payload);
    }

    #[test]
    fn connection_key_table() {
        use rustc_hash::FxHasher;
        use std::hash::{Hash, Hasher};

        let hash_key = |k: &TcpConnectionKey| {
            let mut h = FxHasher::default();
            k.hash(&mut h);
            h.finish()
        };

        let k1 = TcpConnectionKey::new(
            v4(10, 0, 0, 1),
            12345u16.to_be(),
            v4(10, 0, 0, 2),
            80u16.to_be(),
        );
        let k2 = TcpConnectionKey::new(
            v4(10, 0, 0, 1),
            12345u16.to_be(),
            v4(10, 0, 0, 2),
            80u16.to_be(),
        );
        let k_cport = TcpConnectionKey::new(
            v4(10, 0, 0, 1),
            12346u16.to_be(),
            v4(10, 0, 0, 2),
            80u16.to_be(),
        );
        let k_sport = TcpConnectionKey::new(
            v4(10, 0, 0, 1),
            12345u16.to_be(),
            v4(10, 0, 0, 2),
            443u16.to_be(),
        );
        let k_ip = TcpConnectionKey::new(
            v4(10, 0, 0, 99),
            12345u16.to_be(),
            v4(10, 0, 0, 2),
            80u16.to_be(),
        );

        assert_eq!(hash_key(&k1), hash_key(&k2));
        assert_ne!(hash_key(&k1), hash_key(&k_cport));
        assert_ne!(hash_key(&k1), hash_key(&k_sport));
        assert_ne!(hash_key(&k1), hash_key(&k_ip));

        let v6_a = TcpConnectionKey::new(1u128, 5000u16.to_be(), 1u128, 8080u16.to_be());
        let v6_b = TcpConnectionKey::new(1u128, 5000u16.to_be(), 1u128, 8080u16.to_be());
        assert_eq!(hash_key(&v6_a), hash_key(&v6_b));

        let mut table = TcpConnectionTable::new();
        table.get_or_create(k1);
        table.get_or_create(k_cport);
        assert_eq!(table.active_connections(), 2);
        assert!(table.get_mut(&k2).is_some());
        assert!(table.remove(&k1).is_some());
        assert_eq!(table.active_connections(), 1);
        assert!(table.get_mut(&k1).is_none());
    }
}
