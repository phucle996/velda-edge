use std::sync::{OnceLock, RwLock};

use velda_core::lut::ip::is_v4_u128;

use crate::connect::{format_raw_addr, raw_to_socket2_addr, socket_addr_to_raw};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SocketRole {
    Traffic,
    Shadow,
    Management,
}

impl std::fmt::Display for SocketRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Traffic => write!(f, "Traffic"),
            Self::Shadow => write!(f, "Shadow"),
            Self::Management => write!(f, "Management"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SocketProtocol {
    Tcp,
    Udp,
    Uds,
}

impl std::fmt::Display for SocketProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tcp => write!(f, "TCP"),
            Self::Udp => write!(f, "UDP"),
            Self::Uds => write!(f, "UDS"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SocketClaim {
    pub protocol: SocketProtocol,
    pub addr: Option<(u128, u16)>,
    pub path: Option<String>,
    pub role: SocketRole,
    pub owner_id: String,
}

#[derive(Debug)]
pub enum SocketError {
    Conflict {
        existing_owner: String,
        existing_role: SocketRole,
        conflicting_owner: String,
        conflicting_role: SocketRole,
        binding: String,
    },
    Io(std::io::Error),
}

impl std::fmt::Display for SocketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict {
                existing_owner,
                existing_role,
                conflicting_owner,
                conflicting_role,
                binding,
            } => write!(
                f,
                "Socket conflict on {binding}: already claimed by {existing_owner} ({existing_role}) when claimed by {conflicting_owner} ({conflicting_role})"
            ),
            Self::Io(err) => write!(f, "Socket I/O error: {err}"),
        }
    }
}

impl std::error::Error for SocketError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for SocketError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Debug, Default)]
pub struct SocketManager {
    claims: RwLock<Vec<SocketClaim>>,
}

static GLOBAL_SOCKET_MANAGER: OnceLock<SocketManager> = OnceLock::new();

pub fn global_socket_manager() -> &'static SocketManager {
    GLOBAL_SOCKET_MANAGER.get_or_init(SocketManager::new)
}

impl SocketManager {
    pub fn new() -> Self {
        Self {
            claims: RwLock::new(Vec::new()),
        }
    }

    pub fn register_traffic_socket(
        &self,
        ip: u128,
        port_be: u16,
        protocol: SocketProtocol,
        listener_id: impl Into<String>,
    ) -> Result<(), SocketError> {
        self.register_claim(SocketClaim {
            protocol,
            addr: Some((ip, port_be)),
            path: None,
            role: SocketRole::Traffic,
            owner_id: listener_id.into(),
        })
    }

    pub fn replace_traffic_sockets(
        &self,
        desired: &[(u128, u16, SocketProtocol, String)],
    ) -> Result<(), SocketError> {
        let mut claims = self.claims.write().unwrap();

        for (idx, (ip, port_be, protocol, owner_id)) in desired.iter().enumerate() {
            for existing in claims.iter() {
                if existing.role == SocketRole::Traffic {
                    continue;
                }
                if existing.protocol == *protocol
                    && existing.addr == Some((*ip, *port_be))
                    && existing.owner_id != *owner_id
                {
                    return Err(SocketError::Conflict {
                        existing_owner: existing.owner_id.clone(),
                        existing_role: existing.role,
                        conflicting_owner: owner_id.clone(),
                        conflicting_role: SocketRole::Traffic,
                        binding: format_raw_addr(*ip, *port_be),
                    });
                }
            }
            for (prev_ip, prev_port_be, prev_proto, prev_owner) in &desired[..idx] {
                if prev_proto == protocol
                    && (*prev_ip, *prev_port_be) == (*ip, *port_be)
                    && prev_owner != owner_id
                {
                    return Err(SocketError::Conflict {
                        existing_owner: prev_owner.clone(),
                        existing_role: SocketRole::Traffic,
                        conflicting_owner: owner_id.clone(),
                        conflicting_role: SocketRole::Traffic,
                        binding: format_raw_addr(*ip, *port_be),
                    });
                }
            }
        }

        claims.retain(|c| c.role != SocketRole::Traffic);
        for (ip, port_be, protocol, owner_id) in desired {
            let duplicate = claims.iter().any(|c| {
                c.role == SocketRole::Traffic
                    && c.protocol == *protocol
                    && c.addr == Some((*ip, *port_be))
                    && c.owner_id == *owner_id
            });
            if !duplicate {
                claims.push(SocketClaim {
                    protocol: *protocol,
                    addr: Some((*ip, *port_be)),
                    path: None,
                    role: SocketRole::Traffic,
                    owner_id: owner_id.clone(),
                });
            }
        }
        Ok(())
    }

    pub fn register_management_uds(
        &self,
        path: impl Into<String>,
        management_id: impl Into<String>,
    ) -> Result<(), SocketError> {
        self.register_claim(SocketClaim {
            protocol: SocketProtocol::Uds,
            addr: None,
            path: Some(path.into()),
            role: SocketRole::Management,
            owner_id: management_id.into(),
        })
    }

    pub fn acquire_shadow_tcp(
        &self,
        ip: u128,
        port_be: u16,
        shadow_id: impl Into<String>,
    ) -> Result<std::net::TcpListener, SocketError> {
        self.acquire_tcp_for_role(ip, port_be, shadow_id, SocketRole::Shadow)
    }

    pub fn acquire_management_tcp(
        &self,
        ip: u128,
        port_be: u16,
        management_id: impl Into<String>,
    ) -> Result<std::net::TcpListener, SocketError> {
        self.acquire_tcp_for_role(ip, port_be, management_id, SocketRole::Management)
    }

    fn acquire_tcp_for_role(
        &self,
        ip: u128,
        port_be: u16,
        owner_id: impl Into<String>,
        role: SocketRole,
    ) -> Result<std::net::TcpListener, SocketError> {
        let owner_id = owner_id.into();
        let mut claims = self.claims.write().unwrap();

        for existing in claims.iter() {
            if existing.protocol == SocketProtocol::Tcp
                && existing.addr == Some((ip, port_be))
                && existing.owner_id != owner_id
            {
                return Err(SocketError::Conflict {
                    existing_owner: existing.owner_id.clone(),
                    existing_role: existing.role,
                    conflicting_owner: owner_id,
                    conflicting_role: role,
                    binding: format_raw_addr(ip, port_be),
                });
            }
        }

        let is_v4 = is_v4_u128(ip);
        let domain = if is_v4 {
            socket2::Domain::IPV4
        } else {
            socket2::Domain::IPV6
        };
        let socket =
            socket2::Socket::new(domain, socket2::Type::STREAM, None).map_err(SocketError::Io)?;
        socket.set_reuse_address(true).map_err(SocketError::Io)?;
        #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
        {
            use std::os::unix::io::AsRawFd;
            let opt: libc::c_int = 1;
            let _ = crate::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                &opt,
            );
        }
        let s2_addr = raw_to_socket2_addr(ip, port_be, if is_v4 { 0 } else { 1 });
        socket.bind(&s2_addr).map_err(SocketError::Io)?;
        socket.listen(1024).map_err(SocketError::Io)?;
        let listener: std::net::TcpListener = socket.into();

        if let Some(pos) = claims.iter().position(|c| {
            c.protocol == SocketProtocol::Tcp
                && c.addr == Some((ip, port_be))
                && c.owner_id == owner_id
        }) {
            claims[pos].role = role;
        } else {
            claims.push(SocketClaim {
                protocol: SocketProtocol::Tcp,
                addr: Some((ip, port_be)),
                path: None,
                role,
                owner_id,
            });
        }

        Ok(listener)
    }

    pub fn release_shadow_tcp(&self, shadow_id: &str) {
        self.release_tcp_for_role(shadow_id, SocketRole::Shadow);
    }

    pub fn release_management_tcp(&self, management_id: &str) {
        self.release_tcp_for_role(management_id, SocketRole::Management);
    }

    fn release_tcp_for_role(&self, owner_id: &str, role: SocketRole) {
        if let Ok(mut claims) = self.claims.write() {
            claims.retain(|c| {
                !(c.role == role && c.owner_id == owner_id && c.protocol == SocketProtocol::Tcp)
            });
        }
    }

    pub fn acquire_shadow_udp(
        &self,
        ip: u128,
        port_be: u16,
        shadow_id: impl Into<String>,
    ) -> Result<std::net::UdpSocket, SocketError> {
        let shadow_id = shadow_id.into();
        let mut claims = self.claims.write().unwrap();

        if port_be != 0 {
            for existing in claims.iter() {
                if existing.protocol == SocketProtocol::Udp
                    && existing.addr == Some((ip, port_be))
                    && existing.owner_id != shadow_id
                {
                    return Err(SocketError::Conflict {
                        existing_owner: existing.owner_id.clone(),
                        existing_role: existing.role,
                        conflicting_owner: shadow_id,
                        conflicting_role: SocketRole::Shadow,
                        binding: format_raw_addr(ip, port_be),
                    });
                }
            }
        }

        let is_v4 = is_v4_u128(ip);
        let domain = if is_v4 {
            socket2::Domain::IPV4
        } else {
            socket2::Domain::IPV6
        };
        let socket =
            socket2::Socket::new(domain, socket2::Type::DGRAM, None).map_err(SocketError::Io)?;
        socket.set_reuse_address(true).map_err(SocketError::Io)?;
        #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
        if port_be != 0 {
            use std::os::unix::io::AsRawFd;
            let opt: libc::c_int = 1;
            let _ = crate::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                &opt,
            );
        }
        let s2_addr = raw_to_socket2_addr(ip, port_be, if is_v4 { 0 } else { 1 });
        socket.bind(&s2_addr).map_err(SocketError::Io)?;
        let std_socket: std::net::UdpSocket = socket.into();
        let (actual_ip, actual_port_be) = std_socket
            .local_addr()
            .map(socket_addr_to_raw)
            .unwrap_or((ip, port_be));

        if let Some(pos) = claims.iter().position(|c| {
            c.protocol == SocketProtocol::Udp
                && c.addr == Some((actual_ip, actual_port_be))
                && c.owner_id == shadow_id
        }) {
            claims[pos].role = SocketRole::Shadow;
        } else {
            claims.push(SocketClaim {
                protocol: SocketProtocol::Udp,
                addr: Some((actual_ip, actual_port_be)),
                path: None,
                role: SocketRole::Shadow,
                owner_id: shadow_id,
            });
        }

        Ok(std_socket)
    }

    pub fn release_shadow_udp(&self, shadow_id: &str) {
        if let Ok(mut claims) = self.claims.write() {
            claims.retain(|c| {
                !(c.role == SocketRole::Shadow
                    && c.owner_id == shadow_id
                    && c.protocol == SocketProtocol::Udp)
            });
        }
    }

    fn register_claim(&self, claim: SocketClaim) -> Result<(), SocketError> {
        let mut claims = self.claims.write().unwrap();

        for existing in claims.iter() {
            let collision = match (claim.protocol, existing.protocol) {
                (SocketProtocol::Uds, SocketProtocol::Uds) => {
                    claim.path.is_some() && claim.path == existing.path
                }
                (p1, p2) if p1 == p2 => claim.addr.is_some() && claim.addr == existing.addr,
                _ => false,
            };

            if !collision || existing.owner_id == claim.owner_id {
                continue;
            }

            let binding = claim
                .addr
                .map(|(ip, port_be)| format_raw_addr(ip, port_be))
                .or_else(|| claim.path.clone())
                .unwrap_or_else(|| "unknown".into());

            return Err(SocketError::Conflict {
                existing_owner: existing.owner_id.clone(),
                existing_role: existing.role,
                conflicting_owner: claim.owner_id,
                conflicting_role: claim.role,
                binding,
            });
        }

        if let Some(existing) = claims.iter_mut().find(|e| {
            e.protocol == claim.protocol
                && e.addr == claim.addr
                && e.path == claim.path
                && e.owner_id == claim.owner_id
        }) {
            existing.role = claim.role;
            return Ok(());
        }

        claims.push(claim);
        Ok(())
    }

    pub fn is_claimed(&self, ip: u128, port_be: u16, protocol: SocketProtocol) -> bool {
        self.claims
            .read()
            .unwrap()
            .iter()
            .any(|c| c.protocol == protocol && c.addr == Some((ip, port_be)))
    }

    pub fn claims(&self) -> Vec<SocketClaim> {
        self.claims.read().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_and_shadow() {
        let mgr = SocketManager::new();
        let loopback = velda_core::lut::ip::v4_to_u128(0x7F00_0001);
        let port1_be = 18080u16.to_be();
        let port2_be = 19090u16.to_be();

        mgr.register_traffic_socket(loopback, port1_be, SocketProtocol::Tcp, "listener-http")
            .unwrap();
        assert!(
            mgr.acquire_shadow_tcp(loopback, port1_be, "prometheus_exporter")
                .is_err()
        );
        assert!(
            mgr.acquire_shadow_tcp(loopback, port2_be, "prometheus_exporter")
                .is_ok()
        );

        mgr.release_shadow_tcp("prometheus_exporter");
        assert_eq!(mgr.claims().len(), 1);
    }
}
