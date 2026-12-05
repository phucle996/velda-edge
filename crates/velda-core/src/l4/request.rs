#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone)]
pub struct L4Request {
    pub connection_id: u64,
    pub protocol: TransportProtocol,
    pub peer_ip: u128,
    pub peer_port_be: u16,
    pub local_ip: u128,
    pub local_port_be: u16,
    pub original_dst_ip: u128,
    pub original_dst_port_be: u16,
}

impl L4Request {
    #[inline]
    pub const fn new(
        connection_id: u64,
        protocol: TransportProtocol,
        peer_ip: u128,
        peer_port_be: u16,
        local_ip: u128,
        local_port_be: u16,
    ) -> Self {
        Self {
            connection_id,
            protocol,
            peer_ip,
            peer_port_be,
            local_ip,
            local_port_be,
            original_dst_ip: 0,
            original_dst_port_be: 0,
        }
    }

    #[inline]
    pub const fn with_original_destination(mut self, ip: u128, port_be: u16) -> Self {
        self.original_dst_ip = ip;
        self.original_dst_port_be = port_be;
        self
    }
}
