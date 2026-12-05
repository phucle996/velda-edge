use bitflags::bitflags;
use velda_core::ProtocolFamily;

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
        const GRPC    = 1 << 3;
        const RAW_TCP = 1 << 4;
        const RAW_UDP = 1 << 5;

        const ALL_HTTP = Self::HTTP1.bits() | Self::HTTP2.bits() | Self::HTTP3.bits();

        const ALL_L7   = Self::ALL_HTTP.bits() | Self::GRPC.bits();

        const ALL_L4   = Self::RAW_TCP.bits() | Self::RAW_UDP.bits();
    }
}

impl SupportedProtocols {
    #[inline]
    pub fn supports_family(&self, family: ProtocolFamily) -> bool {
        match family {
            ProtocolFamily::Http => self.intersects(Self::ALL_HTTP),
            ProtocolFamily::Grpc => self.contains(Self::GRPC),
            ProtocolFamily::Raw => self.intersects(Self::ALL_L4),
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
    fn test_access_level_ordering_and_union() {
        assert!(AccessLevel::None < AccessLevel::Read);
        assert!(AccessLevel::Read < AccessLevel::Write);

        assert!(AccessLevel::None.is_none());
        assert!(!AccessLevel::Read.is_none());
        assert!(!AccessLevel::Write.is_none());

        assert!(!AccessLevel::None.can_read());
        assert!(AccessLevel::Read.can_read());
        assert!(AccessLevel::Write.can_read());

        assert!(!AccessLevel::None.can_write());
        assert!(!AccessLevel::Read.can_write());
        assert!(AccessLevel::Write.can_write());

        assert_eq!(
            AccessLevel::None.union(AccessLevel::Read),
            AccessLevel::Read
        );
        assert_eq!(
            AccessLevel::Read.union(AccessLevel::Write),
            AccessLevel::Write
        );
        assert_eq!(
            AccessLevel::Write.union(AccessLevel::Read),
            AccessLevel::Write
        );
    }

    #[test]
    fn test_supported_protocols_matching() {
        let http_only = SupportedProtocols::ALL_HTTP;
        assert!(http_only.supports_family(ProtocolFamily::Http));
        assert!(!http_only.supports_family(ProtocolFamily::Grpc));
        assert!(!http_only.supports_family(ProtocolFamily::Raw));

        let grpc_only = SupportedProtocols::GRPC;
        assert!(!grpc_only.supports_family(ProtocolFamily::Http));
        assert!(grpc_only.supports_family(ProtocolFamily::Grpc));
        assert!(!grpc_only.supports_family(ProtocolFamily::Raw));

        let l7_all = SupportedProtocols::ALL_L7;
        assert!(l7_all.supports_family(ProtocolFamily::Http));
        assert!(l7_all.supports_family(ProtocolFamily::Grpc));
        assert!(!l7_all.supports_family(ProtocolFamily::Raw));

        let raw_all = SupportedProtocols::ALL_L4;
        assert!(!raw_all.supports_family(ProtocolFamily::Http));
        assert!(!raw_all.supports_family(ProtocolFamily::Grpc));
        assert!(raw_all.supports_family(ProtocolFamily::Raw));
    }

    #[test]
    fn test_plugin_capability_union() {
        let cap1 = PluginCapability::header_only(AccessLevel::Read);
        assert!(cap1.is_payload_passthrough());

        let cap2 = PluginCapability::new(AccessLevel::Write, AccessLevel::Read);
        assert!(!cap2.is_payload_passthrough());

        let combined = cap1.union(cap2);
        assert_eq!(combined.header, AccessLevel::Write);
        assert_eq!(combined.payload, AccessLevel::Read);
        assert!(!combined.is_payload_passthrough());
    }
}
