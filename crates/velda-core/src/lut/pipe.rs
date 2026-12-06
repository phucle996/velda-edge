use serde::{Deserialize, Serialize};

use super::protocol::WireProtocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PipeKind {
    BufferedH1H1 = 0,
    ServerStreamH1H1 = 1,
    ClientStreamH1H1 = 2,
    DuplexH1H1 = 3,
    BufferedH1H2 = 4,
    ServerStreamH1H2 = 5,
    ClientStreamH1H2 = 6,
    DuplexH1H2 = 7,
    BufferedH1H3 = 8,
    ServerStreamH1H3 = 9,
    ClientStreamH1H3 = 10,
    DuplexH1H3 = 11,

    BufferedH2H1 = 12,
    ServerStreamH2H1 = 13,
    ClientStreamH2H1 = 14,
    DuplexH2H1 = 15,
    BufferedH2H2 = 16,
    ServerStreamH2H2 = 17,
    ClientStreamH2H2 = 18,
    DuplexH2H2 = 19,
    BufferedH2H3 = 20,
    ServerStreamH2H3 = 21,
    ClientStreamH2H3 = 22,
    DuplexH2H3 = 23,

    BufferedH3H1 = 24,
    ServerStreamH3H1 = 25,
    ClientStreamH3H1 = 26,
    DuplexH3H1 = 27,
    BufferedH3H2 = 28,
    ServerStreamH3H2 = 29,
    ClientStreamH3H2 = 30,
    DuplexH3H2 = 31,
    BufferedH3H3 = 32,
    ServerStreamH3H3 = 33,
    ClientStreamH3H3 = 34,
    DuplexH3H3 = 35,

    BufferedGrpcTcpTcp = 36,
    ServerStreamGrpcTcpTcp = 37,
    ClientStreamGrpcTcpTcp = 38,
    DuplexGrpcTcpTcp = 39,
    BufferedGrpcTcpUdp = 40,
    ServerStreamGrpcTcpUdp = 41,
    ClientStreamGrpcTcpUdp = 42,
    DuplexGrpcTcpUdp = 43,
    BufferedGrpcTcpRdma = 44,
    ServerStreamGrpcTcpRdma = 45,
    ClientStreamGrpcTcpRdma = 46,
    DuplexGrpcTcpRdma = 47,

    BufferedGrpcUdpTcp = 48,
    ServerStreamGrpcUdpTcp = 49,
    ClientStreamGrpcUdpTcp = 50,
    DuplexGrpcUdpTcp = 51,
    BufferedGrpcUdpUdp = 52,
    ServerStreamGrpcUdpUdp = 53,
    ClientStreamGrpcUdpUdp = 54,
    DuplexGrpcUdpUdp = 55,
    BufferedGrpcUdpRdma = 56,
    ServerStreamGrpcUdpRdma = 57,
    ClientStreamGrpcUdpRdma = 58,
    DuplexGrpcUdpRdma = 59,

    TcpTcp = 60,
    TcpRdma = 61,
    UdpUdp = 62,
    UdpRdma = 63,
}

pub static PIPE_NAMES: [&str; 64] = [
    "buffered_h1_h1",
    "server_stream_h1_h1",
    "client_stream_h1_h1",
    "duplex_h1_h1",
    "buffered_h1_h2",
    "server_stream_h1_h2",
    "client_stream_h1_h2",
    "duplex_h1_h2",
    "buffered_h1_h3",
    "server_stream_h1_h3",
    "client_stream_h1_h3",
    "duplex_h1_h3",
    "buffered_h2_h1",
    "server_stream_h2_h1",
    "client_stream_h2_h1",
    "duplex_h2_h1",
    "buffered_h2_h2",
    "server_stream_h2_h2",
    "client_stream_h2_h2",
    "duplex_h2_h2",
    "buffered_h2_h3",
    "server_stream_h2_h3",
    "client_stream_h2_h3",
    "duplex_h2_h3",
    "buffered_h3_h1",
    "server_stream_h3_h1",
    "client_stream_h3_h1",
    "duplex_h3_h1",
    "buffered_h3_h2",
    "server_stream_h3_h2",
    "client_stream_h3_h2",
    "duplex_h3_h2",
    "buffered_h3_h3",
    "server_stream_h3_h3",
    "client_stream_h3_h3",
    "duplex_h3_h3",
    "buffered_grpc_tcp_tcp",
    "server_stream_grpc_tcp_tcp",
    "client_stream_grpc_tcp_tcp",
    "duplex_grpc_tcp_tcp",
    "buffered_grpc_tcp_udp",
    "server_stream_grpc_tcp_udp",
    "client_stream_grpc_tcp_udp",
    "duplex_grpc_tcp_udp",
    "buffered_grpc_tcp_rdma",
    "server_stream_grpc_tcp_rdma",
    "client_stream_grpc_tcp_rdma",
    "duplex_grpc_tcp_rdma",
    "buffered_grpc_udp_tcp",
    "server_stream_grpc_udp_tcp",
    "client_stream_grpc_udp_tcp",
    "duplex_grpc_udp_tcp",
    "buffered_grpc_udp_udp",
    "server_stream_grpc_udp_udp",
    "client_stream_grpc_udp_udp",
    "duplex_grpc_udp_udp",
    "buffered_grpc_udp_rdma",
    "server_stream_grpc_udp_rdma",
    "client_stream_grpc_udp_rdma",
    "duplex_grpc_udp_rdma",
    "tcp_tcp",
    "tcp_rdma",
    "udp_udp",
    "udp_rdma",
];

impl PipeKind {
    pub const COUNT: usize = 64;

    pub const ALL: [Self; 64] = [
        Self::BufferedH1H1,
        Self::ServerStreamH1H1,
        Self::ClientStreamH1H1,
        Self::DuplexH1H1,
        Self::BufferedH1H2,
        Self::ServerStreamH1H2,
        Self::ClientStreamH1H2,
        Self::DuplexH1H2,
        Self::BufferedH1H3,
        Self::ServerStreamH1H3,
        Self::ClientStreamH1H3,
        Self::DuplexH1H3,
        Self::BufferedH2H1,
        Self::ServerStreamH2H1,
        Self::ClientStreamH2H1,
        Self::DuplexH2H1,
        Self::BufferedH2H2,
        Self::ServerStreamH2H2,
        Self::ClientStreamH2H2,
        Self::DuplexH2H2,
        Self::BufferedH2H3,
        Self::ServerStreamH2H3,
        Self::ClientStreamH2H3,
        Self::DuplexH2H3,
        Self::BufferedH3H1,
        Self::ServerStreamH3H1,
        Self::ClientStreamH3H1,
        Self::DuplexH3H1,
        Self::BufferedH3H2,
        Self::ServerStreamH3H2,
        Self::ClientStreamH3H2,
        Self::DuplexH3H2,
        Self::BufferedH3H3,
        Self::ServerStreamH3H3,
        Self::ClientStreamH3H3,
        Self::DuplexH3H3,
        Self::BufferedGrpcTcpTcp,
        Self::ServerStreamGrpcTcpTcp,
        Self::ClientStreamGrpcTcpTcp,
        Self::DuplexGrpcTcpTcp,
        Self::BufferedGrpcTcpUdp,
        Self::ServerStreamGrpcTcpUdp,
        Self::ClientStreamGrpcTcpUdp,
        Self::DuplexGrpcTcpUdp,
        Self::BufferedGrpcTcpRdma,
        Self::ServerStreamGrpcTcpRdma,
        Self::ClientStreamGrpcTcpRdma,
        Self::DuplexGrpcTcpRdma,
        Self::BufferedGrpcUdpTcp,
        Self::ServerStreamGrpcUdpTcp,
        Self::ClientStreamGrpcUdpTcp,
        Self::DuplexGrpcUdpTcp,
        Self::BufferedGrpcUdpUdp,
        Self::ServerStreamGrpcUdpUdp,
        Self::ClientStreamGrpcUdpUdp,
        Self::DuplexGrpcUdpUdp,
        Self::BufferedGrpcUdpRdma,
        Self::ServerStreamGrpcUdpRdma,
        Self::ClientStreamGrpcUdpRdma,
        Self::DuplexGrpcUdpRdma,
        Self::TcpTcp,
        Self::TcpRdma,
        Self::UdpUdp,
        Self::UdpRdma,
    ];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        PIPE_NAMES[self as usize]
    }

    #[inline(always)]
    pub const fn as_bytes(self) -> &'static [u8] {
        PIPE_NAMES[self as usize].as_bytes()
    }

    #[inline(always)]
    pub const fn from_u8(v: u8) -> Option<Self> {
        if (v as usize) < Self::COUNT {
            Some(Self::ALL[v as usize])
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn is_http(self) -> bool {
        (self as u8) < 36
    }

    #[inline(always)]
    pub const fn is_grpc(self) -> bool {
        let v = self as u8;
        v >= 36 && v < 60
    }

    #[inline(always)]
    pub const fn is_raw(self) -> bool {
        (self as u8) >= 60
    }

    #[inline(always)]
    pub const fn downstream_protocol(self) -> WireProtocol {
        match self as u8 {
            0..=11 => WireProtocol::H1,
            12..=23 => WireProtocol::H2,
            24..=35 => WireProtocol::H3,
            36..=47 => WireProtocol::GrpcTcp,
            48..=59 => WireProtocol::GrpcUdp,
            60 | 61 => WireProtocol::RawTcp,
            62 | 63 => WireProtocol::RawUdp,
            _ => WireProtocol::H1,
        }
    }

    #[inline(always)]
    pub const fn upstream_protocol(self) -> WireProtocol {
        match self as u8 {
            0..=3 | 12..=15 | 24..=27 => WireProtocol::H1,
            4..=7 | 16..=19 | 28..=31 => WireProtocol::H2,
            8..=11 | 20..=23 | 32..=35 => WireProtocol::H3,
            36..=39 | 44..=51 | 56..=59 => WireProtocol::GrpcTcp,
            40..=43 | 52..=55 => WireProtocol::GrpcUdp,
            60 | 61 => WireProtocol::RawTcp,
            62 | 63 => WireProtocol::RawUdp,
            _ => WireProtocol::H1,
        }
    }

    #[inline(always)]
    pub const fn pipe_strategy_u8(self) -> u8 {
        let v = self as u8;
        if v < 60 { v % 4 } else { 0 }
    }

    #[inline(always)]
    pub const fn strategy_str(self) -> &'static str {
        match self.pipe_strategy_u8() {
            0 => "buffered",
            1 => "server_stream",
            2 => "client_stream",
            _ => "duplex",
        }
    }

    #[inline(always)]
    pub const fn streaming_mode(self) -> crate::streaming::StreamingMode {
        match self.pipe_strategy_u8() {
            0 => crate::streaming::StreamingMode::DISABLED,
            1 => crate::streaming::StreamingMode::SERVER,
            2 => crate::streaming::StreamingMode::CLIENT,
            _ => crate::streaming::StreamingMode::DUPLEX,
        }
    }

    pub const fn from_protocols(
        downstream_proto: u8,
        upstream_proto: u8,
        pipe_strategy: u8,
    ) -> Self {
        let strat = pipe_strategy & 0x03;
        let id = match downstream_proto {
            0 => match upstream_proto {
                0 => strat,
                1 => 4 + strat,
                2 => 8 + strat,
                _ => strat,
            },
            1 => match upstream_proto {
                0 => 12 + strat,
                1 => 16 + strat,
                2 => 20 + strat,
                _ => 16 + strat,
            },
            2 => match upstream_proto {
                0 => 24 + strat,
                1 => 28 + strat,
                2 => 32 + strat,
                _ => 32 + strat,
            },
            3 => match upstream_proto {
                3 => 36 + strat,
                4 => 40 + strat,
                _ => 44 + strat,
            },
            4 => match upstream_proto {
                3 => 48 + strat,
                4 => 52 + strat,
                _ => 56 + strat,
            },
            5 => match upstream_proto {
                5 => 60,
                _ => 61,
            },
            6 => match upstream_proto {
                6 => 62,
                _ => 63,
            },
            _ => 0,
        };
        Self::ALL[id as usize]
    }
}

const _: () = assert!(PipeKind::COUNT == PIPE_NAMES.len());
const _: () = assert!(PipeKind::COUNT == PipeKind::ALL.len());
const _: () = assert!(std::mem::size_of::<PipeKind>() == 1);

impl TryFrom<u8> for PipeKind {
    type Error = u8;

    #[inline(always)]
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        Self::from_u8(v).ok_or(v)
    }
}

impl Default for PipeKind {
    #[inline(always)]
    fn default() -> Self {
        Self::BufferedH1H1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_roundtrip() {
        for i in 0..64u8 {
            let p = PipeKind::from_u8(i).unwrap();
            assert_eq!(p as u8, i);
            assert_eq!(PipeKind::ALL[i as usize], p);
            assert_eq!(PIPE_NAMES[i as usize], p.as_str());
        }
        assert!(PipeKind::from_u8(64).is_none());
        assert!(PipeKind::from_u8(255).is_none());
    }

    #[test]
    fn protocols() {
        assert_eq!(
            PipeKind::BufferedH1H1.downstream_protocol(),
            WireProtocol::H1
        );
        assert_eq!(PipeKind::BufferedH1H1.upstream_protocol(), WireProtocol::H1);
        assert_eq!(
            PipeKind::BufferedH2H3.downstream_protocol(),
            WireProtocol::H2
        );
        assert_eq!(PipeKind::BufferedH2H3.upstream_protocol(), WireProtocol::H3);
        assert_eq!(PipeKind::TcpTcp.downstream_protocol(), WireProtocol::RawTcp);
        assert_eq!(PipeKind::TcpTcp.upstream_protocol(), WireProtocol::RawTcp);
        assert_eq!(PipeKind::BufferedH1H1.strategy_str(), "buffered");
        assert_eq!(PipeKind::ServerStreamH1H1.strategy_str(), "server_stream");
        assert_eq!(PipeKind::ClientStreamH1H1.strategy_str(), "client_stream");
        assert_eq!(PipeKind::DuplexH1H1.strategy_str(), "duplex");
        assert_eq!(
            PipeKind::BufferedH1H1.streaming_mode(),
            crate::streaming::StreamingMode::DISABLED
        );
        assert_eq!(
            PipeKind::ServerStreamH1H1.streaming_mode(),
            crate::streaming::StreamingMode::SERVER
        );
        assert_eq!(
            PipeKind::ClientStreamH1H1.streaming_mode(),
            crate::streaming::StreamingMode::CLIENT
        );
        assert_eq!(
            PipeKind::DuplexH1H1.streaming_mode(),
            crate::streaming::StreamingMode::DUPLEX
        );
    }
}
