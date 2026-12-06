pub use velda_xdp::XdpConfig;

use crate::error::{IngressError, Result};
pub use crate::sock::{TcpBinding, TcpIngress, UdpBinding, UdpIngress};
pub use crate::xdp::XdpIngress;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngressBinding {
    Tcp(TcpBinding),
    Udp(UdpBinding),
    XdpTcp(TcpBinding, XdpConfig),
    XdpUdp(UdpBinding, XdpConfig),
}

impl IngressBinding {
    pub fn tcp(binding: TcpBinding) -> Self {
        Self::Tcp(binding)
    }

    pub fn udp(binding: UdpBinding) -> Self {
        Self::Udp(binding)
    }

    pub fn with_xdp(self, xdp: Option<XdpConfig>) -> Self {
        match (self, xdp) {
            (Self::Tcp(b), Some(x)) | (Self::XdpTcp(b, _), Some(x)) => Self::XdpTcp(b, x),
            (Self::Udp(b), Some(x)) | (Self::XdpUdp(b, _), Some(x)) => Self::XdpUdp(b, x),
            (Self::XdpTcp(b, _), None) => Self::Tcp(b),
            (Self::XdpUdp(b, _), None) => Self::Udp(b),
            (other, None) => other,
        }
    }

    #[inline]
    pub fn xdp(&self) -> Option<&XdpConfig> {
        match self {
            Self::XdpTcp(_, x) | Self::XdpUdp(_, x) => Some(x),
            Self::Tcp(_) | Self::Udp(_) => None,
        }
    }

    pub fn from_transport(
        id: impl Into<String>,
        ip: u128,
        port_be: u16,
        transport_protocol: impl AsRef<str>,
        tls_enabled: bool,
    ) -> Result<Self> {
        let tp = transport_protocol.as_ref();
        let id_str = id.into();
        if tp.eq_ignore_ascii_case("tcp") {
            return Ok(Self::Tcp(TcpBinding::new(id_str, ip, port_be, tls_enabled)));
        }
        if tp.eq_ignore_ascii_case("udp") {
            return Ok(Self::Udp(UdpBinding::new(id_str, ip, port_be, tls_enabled)));
        }
        Err(IngressError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "unsupported transport protocol '{tp}' for listener '{id_str}' (must be 'tcp' or 'udp')"
            ),
        )))
    }

    #[inline]
    pub fn id(&self) -> &str {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => &b.id,
            Self::Udp(b) | Self::XdpUdp(b, _) => &b.id,
        }
    }

    #[inline]
    pub const fn listener_id(&self) -> u32 {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => b.listener_id,
            Self::Udp(b) | Self::XdpUdp(b, _) => b.listener_id,
        }
    }

    #[inline]
    pub fn addr(&self) -> (u128, u16) {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => (b.ip, b.port_be),
            Self::Udp(b) | Self::XdpUdp(b, _) => (b.ip, b.port_be),
        }
    }

    #[inline]
    pub const fn is_tcp(&self) -> bool {
        matches!(self, Self::Tcp(_) | Self::XdpTcp(_, _))
    }

    #[inline]
    pub const fn is_udp(&self) -> bool {
        matches!(self, Self::Udp(_) | Self::XdpUdp(_, _))
    }

    #[inline]
    pub const fn is_xdp(&self) -> bool {
        matches!(self, Self::XdpTcp(_, _) | Self::XdpUdp(_, _))
    }

    #[inline]
    pub const fn tls_enabled(&self) -> bool {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => b.tls_enabled,
            Self::Udp(b) | Self::XdpUdp(b, _) => b.tls_enabled,
        }
    }

    #[inline]
    pub const fn as_tcp(&self) -> Option<&TcpBinding> {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => Some(b),
            Self::Udp(_) | Self::XdpUdp(_, _) => None,
        }
    }

    #[inline]
    pub fn as_tcp_mut(&mut self) -> Option<&mut TcpBinding> {
        match self {
            Self::Tcp(b) | Self::XdpTcp(b, _) => Some(b),
            Self::Udp(_) | Self::XdpUdp(_, _) => None,
        }
    }

    #[inline]
    pub const fn as_udp(&self) -> Option<&UdpBinding> {
        match self {
            Self::Udp(b) | Self::XdpUdp(b, _) => Some(b),
            Self::Tcp(_) | Self::XdpTcp(_, _) => None,
        }
    }

    #[inline]
    pub fn as_udp_mut(&mut self) -> Option<&mut UdpBinding> {
        match self {
            Self::Udp(b) | Self::XdpUdp(b, _) => Some(b),
            Self::Tcp(_) | Self::XdpTcp(_, _) => None,
        }
    }
}
