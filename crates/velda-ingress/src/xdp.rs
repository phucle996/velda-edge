use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use tokio::io::unix::AsyncFd;
use tokio::sync::watch;
use tokio::task::JoinSet;
use velda_sock::{Connection, Datagram};
use velda_xdp::ffi::xdp_desc;
use velda_xdp::stack::frame::{
    ETHER_TYPE_IPV4, IP_PROTO_UDP, parse_ethernet_frame, parse_ipv4_header,
};
use velda_xdp::stack::udp::parse_udp_header;
use velda_xdp::{XdpConfig, XdpEngineKind, XdpListener, XdpRxHalf};

use crate::error::Result;
use crate::sock::{TcpBinding, TcpIngress, UdpBinding, UdpIngress};
use crate::udp_socket::IngressUdpSocket;

#[derive(Debug)]
pub struct XdpIngress {
    id: Arc<str>,
    listener_id: u32,
    shard_id: usize,
    xdp_listener: XdpListener,
    tcp_companion: Option<Arc<TcpIngress>>,
    udp_companion: Option<Arc<UdpIngress>>,
}

impl XdpIngress {
    pub fn bind_tcp_shard(
        tcp_binding: TcpBinding,
        mut xdp_config: XdpConfig,
        shard_id: usize,
        addr_override: Option<(u128, u16)>,
    ) -> Result<Self> {
        let id: Arc<str> = Arc::from(tcp_binding.id.as_str());
        let listener_id = tcp_binding.listener_id;
        let port_be = addr_override.map_or(tcp_binding.port_be, |(_, p)| p);
        xdp_config.target_proto = 6;
        xdp_config.target_port_be = port_be;
        let xdp_listener = XdpListener::bind_kernel(xdp_config)?;
        let tcp_companion = match xdp_listener.config().engine_kind {
            XdpEngineKind::PassFilter => Some(Arc::new(TcpIngress::bind_shard(
                tcp_binding,
                shard_id,
                addr_override,
            )?)),
            XdpEngineKind::AfXdp => None,
        };
        Ok(Self {
            id,
            listener_id,
            shard_id,
            xdp_listener,
            tcp_companion,
            udp_companion: None,
        })
    }

    pub fn bind_udp_shard(
        udp_binding: UdpBinding,
        mut xdp_config: XdpConfig,
        shard_id: usize,
        addr_override: Option<(u128, u16)>,
    ) -> Result<Self> {
        let id: Arc<str> = Arc::from(udp_binding.id.as_str());
        let listener_id = udp_binding.listener_id;
        let port_be = addr_override.map_or(udp_binding.port_be, |(_, p)| p);
        xdp_config.target_proto = IP_PROTO_UDP;
        xdp_config.target_port_be = port_be;
        if xdp_config.engine_kind == XdpEngineKind::AfXdp
            && let Ok(profile) = velda_xdp::probe::probe_interface(&xdp_config.interface)
        {
            xdp_config.queue_id = (shard_id as u32) % profile.rx_queues.max(1);
        }
        let xdp_listener = XdpListener::bind_kernel(xdp_config)?;
        let udp_companion = Some(Arc::new(UdpIngress::bind_shard(
            udp_binding,
            shard_id,
            addr_override,
        )?));
        Ok(Self {
            id,
            listener_id,
            shard_id,
            xdp_listener,
            tcp_companion: None,
            udp_companion,
        })
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[inline]
    pub fn listener_id(&self) -> u32 {
        self.listener_id
    }

    #[inline]
    pub fn xdp_listener(&self) -> &XdpListener {
        &self.xdp_listener
    }

    #[inline]
    pub fn tcp_companion(&self) -> Option<&Arc<TcpIngress>> {
        self.tcp_companion.as_ref()
    }

    #[inline]
    pub fn udp_companion(&self) -> Option<&Arc<UdpIngress>> {
        self.udp_companion.as_ref()
    }

    pub fn spawn_tcp_loops<H, Fut>(
        self,
        tasks: &mut JoinSet<()>,
        mut shutdown: watch::Receiver<bool>,
        handler: H,
    ) -> Option<(u128, u16)>
    where
        H: Fn(Connection) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let local_addr = self.tcp_companion.as_ref().map(|tcp_comp| {
            let addr = tcp_comp.local_addr();
            TcpIngress::spawn_accept_loop(Arc::clone(tcp_comp), tasks, shutdown.clone(), handler);
            addr
        });
        let xdp_listener = self.xdp_listener;
        let id = self.id;
        let shard_id = self.shard_id;
        tasks.spawn(async move {
            let _ = shutdown.changed().await;
            if shard_id == 0 {
                let stats = xdp_listener.stats();
                tracing::info!(
                    listener_id = %id,
                    engine = xdp_listener.config().engine_kind.as_str(),
                    passed_pkts = stats.passed_pkts,
                    action_pkts = stats.action_pkts,
                    "Detaching XDP TCP listener"
                );
            }
            drop(xdp_listener);
        });
        local_addr
    }

    pub fn spawn_udp_loops<H, Fut>(
        mut self,
        tasks: &mut JoinSet<()>,
        mut shutdown: watch::Receiver<bool>,
        handler: H,
    ) -> Option<(u128, u16)>
    where
        H: Fn(Arc<str>, Arc<IngressUdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let engine = self.xdp_listener.config().engine_kind;
        let local_addr = self.udp_companion.as_ref().map(|u| u.local_addr());
        if engine == XdpEngineKind::AfXdp {
            if let (Some(xsk), Some(udp_comp)) =
                (self.xdp_listener.take_xsk(), self.udp_companion.take())
            {
                let fallback_sock = udp_comp.primary_socket();
                let local_port_be = fallback_sock.local_port_be;
                UdpIngress::spawn_receive_loop(udp_comp, tasks, shutdown.clone(), handler.clone());
                let (rx_half, tx_half) = xsk.into_split();
                let reply_sock = Arc::new(IngressUdpSocket::from_xdp(
                    tx_half,
                    local_port_be,
                    self.shard_id,
                    fallback_sock,
                ));
                let id = self.id;
                let xdp_listener = self.xdp_listener;
                tasks.spawn(async move {
                    run_af_xdp_udp_loop(id, xdp_listener, rx_half, reply_sock, shutdown, handler)
                        .await;
                });
            }
            return local_addr;
        }

        if let Some(udp_comp) = self.udp_companion.take() {
            UdpIngress::spawn_receive_loop(udp_comp, tasks, shutdown.clone(), handler);
        }
        let xdp_listener = self.xdp_listener;
        let id = self.id;
        let shard_id = self.shard_id;
        tasks.spawn(async move {
            let _ = shutdown.changed().await;
            if shard_id == 0 {
                let stats = xdp_listener.stats();
                tracing::info!(
                    listener_id = %id,
                    engine = xdp_listener.config().engine_kind.as_str(),
                    passed_pkts = stats.passed_pkts,
                    action_pkts = stats.action_pkts,
                    "Detaching XDP UDP listener"
                );
            }
            drop(xdp_listener);
        });
        local_addr
    }
}

async fn run_af_xdp_udp_loop<H, Fut>(
    listener_id: Arc<str>,
    xdp_listener: XdpListener,
    xsk_rx: XdpRxHalf,
    reply_sock: Arc<IngressUdpSocket>,
    mut shutdown: watch::Receiver<bool>,
    handler: H,
) where
    H: Fn(Arc<str>, Arc<IngressUdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let queue_id = xsk_rx.queue_id();
    // SAFETY: `XdpRxHalf` keeps the underlying `OwnedFd` alive via `Arc<XdpSocketShared>` for the entire lifetime of `AsyncFd`.
    let mut async_xsk =
        match unsafe { AsyncFd::register_with_interest(xsk_rx, tokio::io::Interest::READABLE) } {
            Ok(fd) => fd,
            Err(err) => {
                tracing::error!(
                    listener_id = %listener_id,
                    queue_id,
                    error = %err,
                    "Failed to register AF_XDP socket with Tokio AsyncFd"
                );
                return;
            }
        };

    let mut descs = [xdp_desc::default(); 64];
    let mut rx_pkts: u64 = 0;

    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            biased;
            _ = shutdown.changed() => break,
            ready = async_xsk.readable_mut() => {
                let Ok(mut guard) = ready else {
                    break;
                };
                let sock = guard.get_inner_mut();
                loop {
                    let count = sock.recv_descs(&mut descs);
                    if count == 0 {
                        guard.clear_ready();
                        break;
                    }
                    for desc in &descs[..count] {
                        let Some(raw) = sock.arena().read_umem_slice(desc.addr, desc.len as usize) else {
                            continue;
                        };
                        let Ok((eth, l3)) = parse_ethernet_frame(raw) else {
                            continue;
                        };
                        if eth.ether_type != ETHER_TYPE_IPV4 {
                            continue;
                        }
                        let Ok((ipv4, l4)) = parse_ipv4_header(l3) else {
                            continue;
                        };
                        if ipv4.protocol != IP_PROTO_UDP {
                            continue;
                        }
                        let Ok((udp, payload)) = parse_udp_header(l4) else {
                            continue;
                        };
                        rx_pkts += 1;
                        reply_sock.record_rx_l2(
                            ipv4.src_ip.to_bits(),
                            eth.src_mac,
                            ipv4.dst_ip.to_bits(),
                            eth.dst_mac,
                        );
                        let (peer_ip, peer_port_be) = velda_sock::socket_addr_to_raw(
                            SocketAddr::new(IpAddr::V4(ipv4.src_ip), udp.src_port),
                        );
                        let (local_ip, local_port_be) = velda_sock::socket_addr_to_raw(
                            SocketAddr::new(IpAddr::V4(ipv4.dst_ip), udp.dst_port),
                        );
                        let dgram = Datagram::new(
                            peer_ip,
                            peer_port_be,
                            local_ip,
                            local_port_be,
                            bytes::Bytes::copy_from_slice(payload),
                        );
                        let fut = handler(
                            Arc::clone(&listener_id),
                            Arc::clone(&reply_sock),
                            dgram,
                        );
                        tokio::spawn(fut);
                    }
                    sock.recycle_rx_descs(&descs[..count]);
                }
            }
        }
    }

    let stats = xdp_listener.stats();
    if let Some(att) = xdp_listener.attachment()
        && let Some(xsk_map) = att.xsk_map()
    {
        let _ = xsk_map.delete_socket(queue_id);
    }
    let (af_xdp_tx_pkts, af_xdp_tx_fallback_pkts) = reply_sock.xdp_tx_stats();
    tracing::info!(
        listener_id = %listener_id,
        queue_id,
        af_xdp_rx_pkts = rx_pkts,
        af_xdp_tx_pkts,
        af_xdp_tx_fallback_pkts,
        bpf_passed_pkts = stats.passed_pkts,
        bpf_redirect_pkts = stats.action_pkts,
        "Stopped AF_XDP UDP receive loop"
    );
    drop(async_xsk);
    drop(xdp_listener);
}
