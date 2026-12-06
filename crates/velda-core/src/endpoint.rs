use std::fmt;

#[repr(C, align(8))]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Endpoint {
    pub ip: u128,
    pub weight: u32,
    pub port_be: u16,
    pub is_v6: u8,
    pub _pad: u8,
}

// QUIRK: u128 is 16-byte aligned on x86_64, rounding 24 bytes of fields up to 32 bytes.
const _: () = assert!(std::mem::size_of::<Endpoint>() == 32);

impl Endpoint {
    #[inline]
    pub const fn from_v4(ip: [u8; 4], port: u16, weight: u32) -> Self {
        let ipv4_u32 = u32::from_be_bytes(ip);
        let mapped = crate::lut::ip::v4_to_u128(ipv4_u32);
        Self {
            ip: mapped,
            weight: if weight == 0 { 1 } else { weight },
            port_be: port.to_be(),
            is_v6: 0,
            _pad: 0,
        }
    }

    #[inline]
    pub const fn from_v6(ip: [u8; 16], port: u16, weight: u32) -> Self {
        Self {
            ip: u128::from_be_bytes(ip),
            weight: if weight == 0 { 1 } else { weight },
            port_be: port.to_be(),
            is_v6: 1,
            _pad: 0,
        }
    }

    #[inline]
    pub const fn from_raw(ip: u128, port_be: u16, weight: u32) -> Self {
        Self {
            ip,
            weight: if weight == 0 { 1 } else { weight },
            port_be,
            is_v6: if crate::lut::ip::is_v4_u128(ip) { 0 } else { 1 },
            _pad: 0,
        }
    }
}

impl fmt::Display for Endpoint {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (buf, len) = crate::lut::ip::format_ip_bytes(self.ip);
        let ip_str = std::str::from_utf8(&buf[..len]).unwrap_or("invalid-ip");
        let port = u16::from_be(self.port_be);
        if self.is_v6 != 0 {
            write!(f, "[{ip_str}]:{port}")
        } else {
            write!(f, "{ip_str}:{port}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_constructors() {
        let ep = Endpoint::from_v4([10, 0, 0, 1], 8080, 10);
        assert_eq!(u16::from_be(ep.port_be), 8080);
        assert_eq!(ep.is_v6, 0);
        assert_eq!(ep.weight, 10);
        assert_eq!(ep.to_string(), "10.0.0.1:8080");

        let ep6 = Endpoint::from_v6(
            [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            9090,
            5,
        );
        assert_eq!(u16::from_be(ep6.port_be), 9090);
        assert_eq!(ep6.is_v6, 1);
        assert_eq!(ep6.weight, 5);
        assert_eq!(ep6.to_string(), "[2001:db8::1]:9090");

        let ep_raw = Endpoint::from_raw(ep.ip, ep.port_be, 0);
        assert_eq!(ep_raw.is_v6, 0);
        assert_eq!(ep_raw.weight, 1);
        assert_eq!(ep_raw.to_string(), "10.0.0.1:8080");
    }
}
