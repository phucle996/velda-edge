use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum WireProtocol {
    H1 = 0,
    H2 = 1,
    H3 = 2,
    GrpcH2 = 3,
    GrpcH3 = 4,
    Tcp = 5,
    Udp = 6,
}

pub static WIRE_PROTOCOL_NAMES: [&str; 7] = [
    "http/1.1", "http/2", "http/3", "grpc/h2", "grpc/h3", "tcp", "udp",
];

impl WireProtocol {
    pub const COUNT: usize = 7;

    pub const ALL: [Self; 7] = [
        Self::H1,
        Self::H2,
        Self::H3,
        Self::GrpcH2,
        Self::GrpcH3,
        Self::Tcp,
        Self::Udp,
    ];

    #[inline(always)]
    pub const fn from_u8(v: u8) -> Self {
        if (v as usize) < Self::COUNT {
            Self::ALL[v as usize]
        } else {
            Self::H1
        }
    }

    #[inline(always)]
    pub const fn try_from_u8(v: u8) -> Option<Self> {
        if (v as usize) < Self::COUNT {
            Some(Self::ALL[v as usize])
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        WIRE_PROTOCOL_NAMES[self as usize]
    }

    #[inline(always)]
    pub const fn as_bytes(self) -> &'static [u8] {
        WIRE_PROTOCOL_NAMES[self as usize].as_bytes()
    }
}

const _: () = assert!(WireProtocol::COUNT == WIRE_PROTOCOL_NAMES.len());
const _: () = assert!(WireProtocol::COUNT == WireProtocol::ALL.len());
const _: () = assert!(std::mem::size_of::<WireProtocol>() == 1);

impl TryFrom<u8> for WireProtocol {
    type Error = u8;

    #[inline(always)]
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        Self::try_from_u8(v).ok_or(v)
    }
}

impl Default for WireProtocol {
    #[inline(always)]
    fn default() -> Self {
        Self::H1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_roundtrip() {
        for i in 0..7u8 {
            let p = WireProtocol::from_u8(i);
            assert_eq!(p as u8, i);
            assert_eq!(WireProtocol::ALL[i as usize], p);
            assert_eq!(WIRE_PROTOCOL_NAMES[i as usize], p.as_str());
            assert_eq!(WireProtocol::try_from_u8(i), Some(p));
        }
        assert_eq!(WireProtocol::from_u8(7), WireProtocol::H1);
        assert_eq!(WireProtocol::from_u8(255), WireProtocol::H1);
        assert!(WireProtocol::try_from_u8(7).is_none());
        assert!(WireProtocol::try_from_u8(255).is_none());
    }
}
