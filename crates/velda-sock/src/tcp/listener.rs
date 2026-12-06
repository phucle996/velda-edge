use tokio::net::{TcpListener as TokioTcpListener, TcpSocket};
use tokio::sync::watch;
use velda_core::lut::ip::is_v4_u128;

use super::config::TcpListenerConfig;
use crate::connect::{
    format_raw_addr, raw_to_socket_addr, sockaddr_storage_to_raw, socket_addr_to_raw,
};
use crate::connection::Connection;
use crate::error::{Result, SockError};

#[derive(Debug)]
pub struct TcpListener {
    listener: TokioTcpListener,
    pub local_ip: u128,
    pub local_port_be: u16,
    config: TcpListenerConfig,
}

impl TcpListener {
    pub fn bind(ip: u128, port_be: u16, config: TcpListenerConfig) -> Result<Self> {
        let is_v4 = is_v4_u128(ip);
        let socket = if is_v4 {
            TcpSocket::new_v4().map_err(SockError::Io)?
        } else {
            TcpSocket::new_v6().map_err(SockError::Io)?
        };

        socket.set_reuseaddr(true).map_err(SockError::Io)?;

        #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
        if config.reuseport
            && let Err(err) = socket.set_reuseport(true)
        {
            tracing::trace!(
                error = %err,
                "SO_REUSEPORT socket option skipped or unsupported on TCP listener"
            );
        }

        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let fd = socket.as_raw_fd();

            if config.freebind {
                let val: libc::c_int = 1;
                let (level, optname) = if is_v4 {
                    (libc::IPPROTO_IP, libc::IP_FREEBIND)
                } else {
                    (libc::IPPROTO_IPV6, libc::IPV6_FREEBIND)
                };
                if crate::setsockopt(fd, level, optname, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "IP_FREEBIND socket option skipped or unsupported"
                    );
                }
            }

            if let Some(secs) = config.defer_accept_secs {
                let val = secs as libc::c_int;
                let _ = crate::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_DEFER_ACCEPT, &val);
            }

            if let Some(backlog) = config.fastopen_backlog {
                let val = backlog as libc::c_int;
                if crate::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_FASTOPEN, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "TCP_FASTOPEN server backlog skipped"
                    );
                }
            }
        }

        if let Some(recv_buf) = config.recv_buffer_size {
            let _ = socket.set_recv_buffer_size(recv_buf as u32);
        }
        if let Some(send_buf) = config.send_buffer_size {
            let _ = socket.set_send_buffer_size(send_buf as u32);
        }

        let addr = raw_to_socket_addr(ip, port_be);
        socket.bind(addr).map_err(|e| SockError::Bind {
            ip,
            port_be,
            source: e,
        })?;

        let listener = socket.listen(config.backlog).map_err(|e| SockError::Bind {
            ip,
            port_be,
            source: e,
        })?;

        let local_addr = listener.local_addr().map_err(|e| SockError::Bind {
            ip,
            port_be,
            source: e,
        })?;
        let (local_ip, local_port_be) = socket_addr_to_raw(local_addr);

        Ok(Self {
            listener,
            local_ip,
            local_port_be,
            config,
        })
    }

    pub fn apply_incoming_cpu(&self, cpu: usize) {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let val = cpu as libc::c_int;
            if crate::setsockopt(
                self.listener.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_INCOMING_CPU,
                &val,
            ) != 0
            {
                tracing::trace!(
                    cpu,
                    errno = std::io::Error::last_os_error().raw_os_error(),
                    "SO_INCOMING_CPU socket option skipped or unsupported by kernel"
                );
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cpu;
        }
    }

    pub fn bind_shard(
        ip: u128,
        port_be: u16,
        config: TcpListenerConfig,
        worker_id: usize,
    ) -> Result<Self> {
        let listener = Self::bind(ip, port_be, config.clone())?;
        // QUIRK: Apply SO_INCOMING_CPU only when hardware RSS covers all workers; otherwise
        // binding SO_INCOMING_CPU funnels all flows to a single worker instead of SO_REUSEPORT hashing.
        let is_loopback = ip == velda_core::lut::ip::v4_to_u128(0x7F00_0001) || ip == 1;
        if config.incoming_cpu
            && !is_loopback
            && let Some(core) = velda_core::hardware::ingress_steering_cpu(worker_id)
        {
            listener.apply_incoming_cpu(core);
        }
        Ok(listener)
    }

    pub fn bind_shards(ip: u128, port_be: u16, config: TcpListenerConfig) -> Result<Vec<Self>> {
        let first = Self::bind_shard(ip, port_be, config.clone(), 0)?;
        let actual_ip = first.local_ip;
        let actual_port_be = first.local_port_be;
        let target_shards = if config.reuseport {
            config.concurrency_shards.max(1)
        } else {
            1
        };

        if target_shards <= 1 {
            return Ok(vec![first]);
        }

        let mut shards = Vec::with_capacity(target_shards);
        shards.push(first);

        for shard_idx in 1..target_shards {
            match Self::bind_shard(actual_ip, actual_port_be, config.clone(), shard_idx) {
                Ok(shard) => shards.push(shard),
                Err(err) => {
                    tracing::warn!(
                        shard = shard_idx,
                        listen_addr = %format_raw_addr(actual_ip, actual_port_be),
                        error = %err,
                        "Failed to bind SO_REUSEPORT listener shard; continuing with existing shards"
                    );
                    break;
                }
            }
        }

        Ok(shards)
    }

    pub fn from_tokio(listener: TokioTcpListener, config: TcpListenerConfig) -> Result<Self> {
        let local_addr = listener.local_addr().map_err(SockError::Io)?;
        let (local_ip, local_port_be) = socket_addr_to_raw(local_addr);
        Ok(Self {
            listener,
            local_ip,
            local_port_be,
            config,
        })
    }

    #[inline]
    pub const fn config(&self) -> &TcpListenerConfig {
        &self.config
    }

    pub async fn accept(&self) -> Result<Connection> {
        let (stream, peer_addr) = self.listener.accept().await.map_err(SockError::Accept)?;
        let (peer_ip, peer_port_be) = socket_addr_to_raw(peer_addr);
        self.setup_accepted_stream(stream, peer_ip, peer_port_be)
    }

    pub fn try_accept(&self) -> Result<Option<Connection>> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::{AsRawFd, FromRawFd};
            let fd = self.listener.as_raw_fd();
            // SAFETY: `sockaddr_storage` is a C POD struct; zero-initialization is valid.
            let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of_val(&storage) as libc::socklen_t;
            // SAFETY: `fd` is a live listener fd and `storage`/`len` point to valid stack buffers.
            let res = unsafe {
                libc::accept4(
                    fd,
                    &mut storage as *mut _ as *mut libc::sockaddr,
                    &mut len,
                    libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                )
            };
            if res < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::WouldBlock {
                    return Ok(None);
                }
                return Err(SockError::Accept(err));
            }
            // SAFETY: `accept4` returned a newly allocated, non-negative, non-blocking TCP fd.
            let std_stream = unsafe { std::net::TcpStream::from_raw_fd(res) };
            let stream = tokio::net::TcpStream::from_std(std_stream).map_err(SockError::Accept)?;
            let (peer_ip, peer_port_be) = sockaddr_storage_to_raw(&storage);
            self.setup_accepted_stream(stream, peer_ip, peer_port_be)
                .map(Some)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(None)
        }
    }

    #[inline]
    fn setup_accepted_stream(
        &self,
        stream: tokio::net::TcpStream,
        peer_ip: u128,
        peer_port_be: u16,
    ) -> Result<Connection> {
        if self.config.nodelay {
            let _ = stream.set_nodelay(true);
        }

        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let fd = stream.as_raw_fd();

            if let Some(rcv) = self.config.recv_buffer_size {
                let val = rcv as libc::c_int;
                let _ = crate::setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVBUF, &val);
            }
            if let Some(snd) = self.config.send_buffer_size {
                let val = snd as libc::c_int;
                let _ = crate::setsockopt(fd, libc::SOL_SOCKET, libc::SO_SNDBUF, &val);
            }
            if self.config.quickack {
                let val: libc::c_int = 1;
                let _ = crate::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_QUICKACK, &val);
            }
            if self.config.bbr
                && crate::setsockopt_bytes(fd, libc::IPPROTO_TCP, libc::TCP_CONGESTION, b"bbr\0")
                    != 0
            {
                tracing::trace!(
                    errno = std::io::Error::last_os_error().raw_os_error(),
                    "TCP_CONGESTION bbr skipped on accepted downstream socket"
                );
            }
            if let Some(busy_poll) = self.config.busy_poll_us {
                let val = busy_poll as libc::c_int;
                if crate::setsockopt(fd, libc::SOL_SOCKET, libc::SO_BUSY_POLL, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "SO_BUSY_POLL skipped on accepted socket"
                    );
                }
            }
            if let Some(lowat) = self.config.notsent_lowat {
                let val = lowat as libc::c_uint;
                if crate::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_NOTSENT_LOWAT, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "TCP_NOTSENT_LOWAT skipped on accepted downstream socket"
                    );
                }
            }
            if let Some(user_timeout) = self.config.user_timeout {
                let val = user_timeout.as_millis().clamp(1000, 300_000) as libc::c_uint;
                if crate::setsockopt(fd, libc::IPPROTO_TCP, libc::TCP_USER_TIMEOUT, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "TCP_USER_TIMEOUT skipped on accepted downstream socket"
                    );
                }
            }
            if self.config.prefer_busy_poll {
                const SO_PREFER_BUSY_POLL: libc::c_int = 69;
                const SO_BUSY_POLL_BUDGET: libc::c_int = 70;
                let one: libc::c_int = 1;
                if crate::setsockopt(fd, libc::SOL_SOCKET, SO_PREFER_BUSY_POLL, &one) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "SO_PREFER_BUSY_POLL skipped on accepted socket"
                    );
                }
                let budget: libc::c_int = 8;
                let _ = crate::setsockopt(fd, libc::SOL_SOCKET, SO_BUSY_POLL_BUDGET, &budget);
            }
            if let Some(rto_min) = self.config.rto_min_us {
                const TCP_RTO_MIN_US: libc::c_int = 45;
                let val = rto_min as libc::c_uint;
                if crate::setsockopt(fd, libc::IPPROTO_TCP, TCP_RTO_MIN_US, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "TCP_RTO_MIN_US skipped on accepted downstream socket"
                    );
                }
            }
            if let Some(delack) = self.config.delack_max_us {
                const TCP_DELACK_MAX_US: libc::c_int = 46;
                let val = delack as libc::c_uint;
                if crate::setsockopt(fd, libc::IPPROTO_TCP, TCP_DELACK_MAX_US, &val) != 0 {
                    tracing::trace!(
                        errno = std::io::Error::last_os_error().raw_os_error(),
                        "TCP_DELACK_MAX_US skipped on accepted downstream socket"
                    );
                }
            }
        }

        let is_unspecified =
            self.local_ip == velda_core::lut::ip::v4_to_u128(0) || self.local_ip == 0;
        let (local_ip, local_port_be) = if is_unspecified {
            stream
                .local_addr()
                .map(socket_addr_to_raw)
                .unwrap_or((self.local_ip, self.local_port_be))
        } else {
            (self.local_ip, self.local_port_be)
        };

        Ok(Connection::new(
            crate::connection::next_connection_id(),
            stream,
            peer_ip,
            peer_port_be,
            local_ip,
            local_port_be,
        ))
    }

    pub async fn accept_with_shutdown(
        &self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<Option<Connection>> {
        loop {
            if *shutdown.borrow() {
                return Ok(None);
            }

            tokio::select! {
                res = shutdown.changed() => {
                    if res.is_err() || *shutdown.borrow() {
                        return Ok(None);
                    }
                }
                res = self.accept() => {
                    return res.map(Some);
                }
            }
        }
    }

    pub async fn serve<F, Fut>(&self, mut shutdown: watch::Receiver<bool>, handler: F) -> Result<()>
    where
        F: Fn(Connection) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        tracing::info!(
            listen_addr = %format_raw_addr(self.local_ip, self.local_port_be),
            "TCP listener started serving"
        );

        let mut backoff = std::time::Duration::from_millis(5);

        loop {
            match self.accept_with_shutdown(&mut shutdown).await {
                Ok(Some(conn)) => {
                    backoff = std::time::Duration::from_millis(5);
                    tracing::debug!(
                        connection_id = %conn.id(),
                        peer = %format_raw_addr(conn.peer_ip, conn.peer_port_be),
                        "Accepted TCP connection"
                    );
                    tokio::spawn(handler(conn));

                    let mut batch = 0;
                    while batch < 32 {
                        if *shutdown.borrow() {
                            break;
                        }
                        match self.try_accept() {
                            Ok(Some(conn)) => {
                                batch += 1;
                                tokio::spawn(handler(conn));
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                }
                Ok(None) => {
                    tracing::info!(
                        listen_addr = %format_raw_addr(self.local_ip, self.local_port_be),
                        "TCP listener shutting down gracefully"
                    );
                    break;
                }
                Err(err) => {
                    tracing::error!(
                        listen_addr = %format_raw_addr(self.local_ip, self.local_port_be),
                        error = %err,
                        "Accept loop error encountered"
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = shutdown.changed() => {}
                    }
                    backoff = (backoff * 2).min(std::time::Duration::from_secs(1));
                }
            }
        }

        Ok(())
    }
}
