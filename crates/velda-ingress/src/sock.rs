use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;

use velda_sock::{
    Connection, Datagram, TcpListener, TcpListenerConfig, UdpSocket, UdpSocketConfig,
    format_raw_addr,
};

use crate::error::Result;
use crate::udp_socket::IngressUdpSocket;

const ACCEPT_BACKOFF_MIN: Duration = Duration::from_millis(5);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpBinding {
    pub id: String,
    pub listener_id: u32,
    pub ip: u128,
    pub port_be: u16,
    pub tls_enabled: bool,
    pub config: TcpListenerConfig,
}

impl TcpBinding {
    pub fn new(id: impl Into<String>, ip: u128, port_be: u16, tls_enabled: bool) -> Self {
        let id = id.into();
        let listener_id = velda_core::fnv1a_hash_32(&id);
        Self {
            id,
            listener_id,
            ip,
            port_be,
            tls_enabled,
            config: TcpListenerConfig::default(),
        }
    }

    #[inline]
    pub const fn listener_id(&self) -> u32 {
        self.listener_id
    }

    pub fn with_config(mut self, config: TcpListenerConfig) -> Self {
        self.config = config;
        self
    }
}

#[derive(Debug)]
pub struct TcpIngress {
    listeners: Vec<TcpListener>,
    binding: TcpBinding,
    listener_id: Arc<str>,
    shard_id: Option<usize>,
}

impl TcpIngress {
    pub fn bind(binding: TcpBinding) -> Result<Self> {
        let listeners =
            TcpListener::bind_shards(binding.ip, binding.port_be, binding.config.clone())?;
        let listener_id = Arc::from(binding.id.as_str());
        Ok(Self {
            listeners,
            binding,
            listener_id,
            shard_id: None,
        })
    }

    pub fn bind_shard(
        binding: TcpBinding,
        shard_id: usize,
        addr_override: Option<(u128, u16)>,
    ) -> Result<Self> {
        let (ip, port_be) = addr_override.unwrap_or((binding.ip, binding.port_be));
        let listener = TcpListener::bind_shard(ip, port_be, binding.config.clone(), shard_id)?;
        let listener_id = Arc::from(binding.id.as_str());
        Ok(Self {
            listeners: vec![listener],
            binding,
            listener_id,
            shard_id: Some(shard_id),
        })
    }

    #[inline]
    pub fn local_addr(&self) -> (u128, u16) {
        (self.listeners[0].local_ip, self.listeners[0].local_port_be)
    }

    #[inline]
    pub fn shard_count(&self) -> usize {
        self.listeners.len()
    }

    #[inline]
    pub const fn binding(&self) -> &TcpBinding {
        &self.binding
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.binding.id
    }

    #[inline]
    pub const fn listener_id(&self) -> u32 {
        self.binding.listener_id
    }

    pub async fn accept(&self) -> Result<Connection> {
        let conn = self.listeners[0].accept().await?;
        Ok(conn.with_listener_id(Arc::clone(&self.listener_id)))
    }

    pub fn try_accept(&self) -> Result<Option<Connection>> {
        self.listeners[0]
            .try_accept()
            .map(|opt| opt.map(|conn| conn.with_listener_id(Arc::clone(&self.listener_id))))
            .map_err(Into::into)
    }

    pub fn spawn_accept_loop<H, Fut>(
        ingress: Arc<Self>,
        tasks: &mut JoinSet<()>,
        shutdown: watch::Receiver<bool>,
        handler: H,
    ) where
        H: Fn(Connection) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        for shard_idx in 0..ingress.listeners.len() {
            let ingress_clone = Arc::clone(&ingress);
            let shutdown_clone = shutdown.clone();
            let handler_clone = handler.clone();
            tasks.spawn(async move {
                Self::run_shard_accept_loop(
                    ingress_clone,
                    shard_idx,
                    shutdown_clone,
                    handler_clone,
                )
                .await;
            });
        }
    }

    async fn run_shard_accept_loop<H, Fut>(
        ingress: Arc<Self>,
        shard_idx: usize,
        mut shutdown: watch::Receiver<bool>,
        handler: H,
    ) where
        H: Fn(Connection) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (local_ip, local_port_be) = ingress.local_addr();
        let local_addr_str = format_raw_addr(local_ip, local_port_be);
        let listener_id = Arc::clone(&ingress.listener_id);
        let log_shard = ingress.shard_id.unwrap_or(shard_idx);
        tracing::debug!(
            listener_id = %listener_id,
            listen_addr = %local_addr_str,
            shard = log_shard,
            "TCP ingress listener shard bound and serving"
        );

        let mut backoff = ACCEPT_BACKOFF_MIN;

        while !*shutdown.borrow() {
            match ingress.listeners[shard_idx]
                .accept_with_shutdown(&mut shutdown)
                .await
            {
                Ok(Some(conn)) => {
                    backoff = ACCEPT_BACKOFF_MIN;
                    tracing::debug!(
                        listener_id = %listener_id,
                        conn_id = %conn.id(),
                        shard = log_shard,
                        peer = %format_raw_addr(conn.peer_ip, conn.peer_port_be),
                        "TCP ingress accepted connection"
                    );
                    tokio::spawn(handler(conn.with_listener_id(Arc::clone(&listener_id))));

                    let mut batch = 0;
                    while batch < 32 && !*shutdown.borrow() {
                        match ingress.listeners[shard_idx].try_accept() {
                            Ok(Some(conn)) => {
                                batch += 1;
                                tracing::debug!(
                                    listener_id = %listener_id,
                                    conn_id = %conn.id(),
                                    shard = log_shard,
                                    peer = %format_raw_addr(conn.peer_ip, conn.peer_port_be),
                                    batch,
                                    "TCP ingress batch-accepted connection"
                                );
                                tokio::spawn(handler(
                                    conn.with_listener_id(Arc::clone(&listener_id)),
                                ));
                            }
                            Ok(None) => break,
                            Err(err) => {
                                tracing::warn!(
                                    listener_id = %listener_id,
                                    shard = log_shard,
                                    error = %err,
                                    "TCP try_accept error during batch drain"
                                );
                                break;
                            }
                        }
                    }
                }
                Ok(None) => {
                    tracing::info!(
                        listener_id = %listener_id,
                        listen_addr = %local_addr_str,
                        shard = log_shard,
                        "TCP ingress loop shutting down"
                    );
                    break;
                }
                Err(err) => {
                    tracing::error!(
                        listener_id = %listener_id,
                        listen_addr = %local_addr_str,
                        shard = log_shard,
                        error = %err,
                        backoff_ms = backoff.as_millis() as u64,
                        "TCP accept error"
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = shutdown.changed() => {}
                    }
                    backoff = (backoff * 2).min(ACCEPT_BACKOFF_MAX);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpBinding {
    pub id: String,
    pub listener_id: u32,
    pub ip: u128,
    pub port_be: u16,
    pub tls_enabled: bool,
    pub config: UdpSocketConfig,
}

impl UdpBinding {
    pub fn new(id: impl Into<String>, ip: u128, port_be: u16, tls_enabled: bool) -> Self {
        let id = id.into();
        let listener_id = velda_core::fnv1a_hash_32(&id);
        Self {
            id,
            listener_id,
            ip,
            port_be,
            tls_enabled,
            config: UdpSocketConfig::default(),
        }
    }

    #[inline]
    pub const fn listener_id(&self) -> u32 {
        self.listener_id
    }

    pub fn with_config(mut self, config: UdpSocketConfig) -> Self {
        self.config = config;
        self
    }
}

#[derive(Debug)]
pub struct UdpIngress {
    sockets: Vec<Arc<UdpSocket>>,
    binding: UdpBinding,
    listener_id: Arc<str>,
    shard_id: Option<usize>,
}

impl UdpIngress {
    pub fn bind(binding: UdpBinding) -> Result<Self> {
        let sockets = UdpSocket::bind_shards(binding.ip, binding.port_be, binding.config.clone())?
            .into_iter()
            .map(Arc::new)
            .collect();
        let listener_id = Arc::from(binding.id.as_str());
        Ok(Self {
            sockets,
            binding,
            listener_id,
            shard_id: None,
        })
    }

    pub fn bind_shard(
        binding: UdpBinding,
        shard_id: usize,
        addr_override: Option<(u128, u16)>,
    ) -> Result<Self> {
        let (ip, port_be) = addr_override.unwrap_or((binding.ip, binding.port_be));
        let socket = UdpSocket::bind_shard(ip, port_be, binding.config.clone(), shard_id)?;
        let listener_id = Arc::from(binding.id.as_str());
        Ok(Self {
            sockets: vec![Arc::new(socket)],
            binding,
            listener_id,
            shard_id: Some(shard_id),
        })
    }

    #[inline]
    pub fn local_addr(&self) -> (u128, u16) {
        (self.sockets[0].local_ip, self.sockets[0].local_port_be)
    }

    #[inline]
    pub fn shard_count(&self) -> usize {
        self.sockets.len()
    }

    #[inline]
    pub const fn binding(&self) -> &UdpBinding {
        &self.binding
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.binding.id
    }

    #[inline]
    pub const fn listener_id(&self) -> u32 {
        self.binding.listener_id
    }

    #[inline]
    pub fn primary_socket(&self) -> Arc<UdpSocket> {
        Arc::clone(&self.sockets[0])
    }

    pub fn spawn_receive_loop<H, Fut>(
        ingress: Arc<Self>,
        tasks: &mut JoinSet<()>,
        shutdown: watch::Receiver<bool>,
        handler: H,
    ) where
        H: Fn(Arc<str>, Arc<IngressUdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        for shard_idx in 0..ingress.sockets.len() {
            let ingress_clone = Arc::clone(&ingress);
            let shutdown_clone = shutdown.clone();
            let handler_clone = handler.clone();
            tasks.spawn(async move {
                Self::run_shard_receive_loop(
                    ingress_clone,
                    shard_idx,
                    shutdown_clone,
                    handler_clone,
                )
                .await;
            });
        }
    }

    async fn run_shard_receive_loop<H, Fut>(
        ingress: Arc<Self>,
        shard_idx: usize,
        mut shutdown: watch::Receiver<bool>,
        handler: H,
    ) where
        H: Fn(Arc<str>, Arc<IngressUdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let socket = Arc::clone(&ingress.sockets[shard_idx]);
        let reply_socket = Arc::new(IngressUdpSocket::from_sock(Arc::clone(&socket)));
        let (local_ip, local_port_be) = ingress.local_addr();
        let local_addr_str = format_raw_addr(local_ip, local_port_be);
        let listener_id = Arc::clone(&ingress.listener_id);
        let log_shard = ingress.shard_id.unwrap_or(shard_idx);
        tracing::info!(
            listener_id = %listener_id,
            listen_addr = %local_addr_str,
            shard = log_shard,
            "UDP ingress socket shard bound and receiving"
        );

        const BATCH_SIZE: usize = 32;
        const SLOT_SIZE: usize = 2048;
        const SLAB_SIZE: usize = BATCH_SIZE * SLOT_SIZE;

        let mut slab = vec![0u8; SLAB_SIZE];
        let mut batch_out = [(0usize, 0u128, 0u16); BATCH_SIZE];

        while !*shutdown.borrow() {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        tracing::info!(
                            listener_id = %listener_id,
                            listen_addr = %local_addr_str,
                            shard = log_shard,
                            "UDP ingress loop shutting down"
                        );
                        break;
                    }
                }
                ready_res = socket.readable() => {
                    if let Err(err) = ready_res {
                        tracing::error!(
                            listener_id = %listener_id,
                            listen_addr = %local_addr_str,
                            shard = log_shard,
                            error = %err,
                            "UDP socket readiness error"
                        );
                        continue;
                    }

                    for _ in 0..16 {
                        let count = socket.try_recv_batch_slab(&mut slab, SLOT_SIZE, &mut batch_out);
                        if count == 0 {
                            break;
                        }

                        for (i, &(n, peer_ip, peer_port_be)) in batch_out[..count].iter().enumerate() {
                            if n == 0 {
                                continue;
                            }
                            let offset = i * SLOT_SIZE;
                            let dgram_bytes = bytes::Bytes::copy_from_slice(&slab[offset..offset + n]);
                            let dgram = Datagram::new(peer_ip, peer_port_be, local_ip, local_port_be, dgram_bytes);
                            handler(Arc::clone(&listener_id), Arc::clone(&reply_socket), dgram).await;
                        }
                    }
                }
            }
        }
    }
}
