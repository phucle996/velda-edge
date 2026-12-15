use bitflags::bitflags;
use velda_core::Protocol;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
#[repr(u8)]
pub enum AccessLevel {
    #[default]
    None = 0,
    Read = 1,
    Write = 2,
}

impl AccessLevel {
    #[inline(always)]
    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    #[inline(always)]
    pub const fn can_read(self) -> bool {
        (self as u8) >= (Self::Read as u8)
    }

    #[inline(always)]
    pub const fn can_write(self) -> bool {
        matches!(self, Self::Write)
    }

    #[inline(always)]
    pub fn union(self, other: Self) -> Self {
        std::cmp::max(self, other)
    }
}

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct SupportedProtocols: u8 {
        const HTTP1   = 1 << 0;
        const HTTP2   = 1 << 1;
        const HTTP3   = 1 << 2;
        const GRPC_H2 = 1 << 3;
        const GRPC_H3 = 1 << 4;
        const TCP     = 1 << 5;
        const UDP     = 1 << 6;

        const ALL_HTTP = Self::HTTP1.bits() | Self::HTTP2.bits() | Self::HTTP3.bits();
        const ALL_GRPC = Self::GRPC_H2.bits() | Self::GRPC_H3.bits();
        const ALL_L7   = Self::ALL_HTTP.bits() | Self::ALL_GRPC.bits();
        const ALL_L4   = Self::TCP.bits() | Self::UDP.bits();
    }
}

impl SupportedProtocols {
    #[inline]
    pub fn supports_protocol(&self, protocol: Protocol) -> bool {
        match protocol {
            Protocol::Http => self.intersects(Self::HTTP1 | Self::HTTP2),
            Protocol::Http3 => self.contains(Self::HTTP3),
            Protocol::GrpcH2 => self.contains(Self::GRPC_H2),
            Protocol::GrpcH3 => self.contains(Self::GRPC_H3),
            Protocol::Tcp | Protocol::Etp => self.contains(Self::TCP),
            Protocol::Udp => self.contains(Self::UDP),
            Protocol::Ai => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Request,
    Response,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct PluginCapability {
    pub header: AccessLevel,
    pub payload: AccessLevel,
}

impl PluginCapability {
    #[inline(always)]
    pub const fn new(header: AccessLevel, payload: AccessLevel) -> Self {
        Self { header, payload }
    }

    #[inline(always)]
    pub const fn header_only(header: AccessLevel) -> Self {
        Self {
            header,
            payload: AccessLevel::None,
        }
    }

    #[inline(always)]
    pub const fn is_payload_passthrough(&self) -> bool {
        self.payload.is_none()
    }

    #[inline(always)]
    pub fn union(self, other: Self) -> Self {
        Self {
            header: self.header.union(other.header),
            payload: self.payload.union(other.payload),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_level_ops() {
        assert!(AccessLevel::None < AccessLevel::Read && AccessLevel::Read < AccessLevel::Write);
        assert!(AccessLevel::None.is_none() && !AccessLevel::Read.is_none());
        assert!(!AccessLevel::None.can_read() && AccessLevel::Read.can_read());
        assert!(!AccessLevel::Read.can_write() && AccessLevel::Write.can_write());
        assert_eq!(
            AccessLevel::None.union(AccessLevel::Read),
            AccessLevel::Read
        );
        assert_eq!(
            AccessLevel::Write.union(AccessLevel::Read),
            AccessLevel::Write
        );
    }

    #[test]
    fn supported_protocols() {
        assert!(SupportedProtocols::ALL_HTTP.supports_protocol(Protocol::Http));
        assert!(SupportedProtocols::ALL_HTTP.supports_protocol(Protocol::Http3));
        assert!(!SupportedProtocols::ALL_HTTP.supports_protocol(Protocol::GrpcH2));
        assert!(!SupportedProtocols::ALL_HTTP.supports_protocol(Protocol::GrpcH3));
        assert!(SupportedProtocols::GRPC_H2.supports_protocol(Protocol::GrpcH2));
        assert!(!SupportedProtocols::GRPC_H2.supports_protocol(Protocol::GrpcH3));
        assert!(SupportedProtocols::GRPC_H3.supports_protocol(Protocol::GrpcH3));
        assert!(!SupportedProtocols::GRPC_H3.supports_protocol(Protocol::GrpcH2));
        assert!(SupportedProtocols::ALL_GRPC.supports_protocol(Protocol::GrpcH2));
        assert!(SupportedProtocols::ALL_GRPC.supports_protocol(Protocol::GrpcH3));
        assert!(!SupportedProtocols::ALL_GRPC.supports_protocol(Protocol::Http));
        assert!(SupportedProtocols::ALL_L7.supports_protocol(Protocol::Http));
        assert!(SupportedProtocols::ALL_L7.supports_protocol(Protocol::Http3));
        assert!(SupportedProtocols::ALL_L7.supports_protocol(Protocol::GrpcH2));
        assert!(SupportedProtocols::ALL_L7.supports_protocol(Protocol::GrpcH3));
        assert!(!SupportedProtocols::ALL_L7.supports_protocol(Protocol::Tcp));
        assert!(!SupportedProtocols::ALL_L7.supports_protocol(Protocol::Udp));
        assert!(SupportedProtocols::TCP.supports_protocol(Protocol::Tcp));
        assert!(!SupportedProtocols::TCP.supports_protocol(Protocol::Udp));
        assert!(SupportedProtocols::UDP.supports_protocol(Protocol::Udp));
        assert!(!SupportedProtocols::UDP.supports_protocol(Protocol::Tcp));
        assert!(SupportedProtocols::ALL_L4.supports_protocol(Protocol::Tcp));
        assert!(SupportedProtocols::ALL_L4.supports_protocol(Protocol::Udp));
    }

    #[test]
    fn capability_union() {
        let a = PluginCapability::header_only(AccessLevel::Read);
        let b = PluginCapability::new(AccessLevel::Write, AccessLevel::Read);
        assert!(a.is_payload_passthrough() && !b.is_payload_passthrough());
        let c = a.union(b);
        assert_eq!(c.header, AccessLevel::Write);
        assert_eq!(c.payload, AccessLevel::Read);
    }
}
