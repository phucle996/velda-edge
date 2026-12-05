pub mod connect;
pub mod connection;
pub mod error;
pub mod socket;
pub mod tcp;
pub mod udp;

pub use connect::{
    connect_tcp_endpoint, connect_tcp_raw, connect_udp_endpoint, connect_udp_raw, format_raw_addr,
    raw_to_sockaddr_storage, raw_to_sockaddr_storage_u128, raw_to_socket_addr, raw_to_socket2_addr,
    sockaddr_storage_to_raw, socket_addr_to_raw,
};
pub use connection::{Connection, ConnectionReader, ConnectionWriter, next_connection_id};
pub use error::{Result, SockError};
pub use tcp::{
    TcpListener, TcpListenerConfig, TransferStats, forward_bidirectional, forward_connection,
};
pub use udp::{Datagram, UdpSocket, UdpSocketConfig};

#[cfg(unix)]
#[inline]
pub(crate) fn setsockopt<T>(
    fd: libc::c_int,
    level: libc::c_int,
    optname: libc::c_int,
    val: &T,
) -> libc::c_int {
    // SAFETY: `val` is a valid aligned reference of size `size_of::<T>()` for the syscall duration.
    unsafe {
        libc::setsockopt(
            fd,
            level,
            optname,
            val as *const T as *const libc::c_void,
            std::mem::size_of::<T>() as libc::socklen_t,
        )
    }
}

#[cfg(target_os = "linux")]
#[inline]
pub(crate) fn setsockopt_bytes(
    fd: libc::c_int,
    level: libc::c_int,
    optname: libc::c_int,
    val: &[u8],
) -> libc::c_int {
    // SAFETY: `val` is a valid byte slice of length `val.len()` for the syscall duration.
    unsafe {
        libc::setsockopt(
            fd,
            level,
            optname,
            val.as_ptr() as *const libc::c_void,
            val.len() as libc::socklen_t,
        )
    }
}
