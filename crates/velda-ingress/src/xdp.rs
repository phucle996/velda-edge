use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use tokio::io::unix::AsyncFd;
use tokio::sync::watch;
use tokio::task::JoinSet;
use velda_sock::{Connection, Datagram, UdpSocket};
use velda_xdp::ffi::xdp_desc;
use velda_xdp::stack::frame::{
    ETHER_TYPE_IPV4, IP_PROTO_UDP, parse_ethernet_frame, parse_ipv4_header,
};
use velda_xdp::stack::udp::parse_udp_header;
use velda_xdp::{BpfSockMap, XdpConfig, XdpEngineKind, XdpListener, XdpSocket};

use crate::error::Result;
use crate::sock::{TcpBinding, TcpIngress, UdpBinding, UdpIngress};

static SOCKMAP_REGISTRY: OnceLock<Mutex<HashMap<u32, Weak<BpfSockMap>>>> = OnceLock::new();

fn sockmaps() -> &'static Mutex<HashMap<u32, Weak<BpfSockMap>>> {
    SOCKMAP_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn lookup_sockmap(listener_id: u32) -> Option<Arc<BpfSockMap>> {
    sockmaps()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&listener_id)
        .and_then(Weak::upgrade)
}

fn get_or_create_sockmap(listener_id: u32) -> Result<Arc<BpfSockMap>> {
    let mut reg = sockmaps().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = reg.get(&listener_id).and_then(Weak::upgrade) {
        return Ok(existing);
    }
    let created = BpfSockMap::create_kernel(65_536)?;
    reg.insert(listener_id, Arc::downgrade(&created));
    Ok(created)
}

#[derive(Debug)]
pub struct XdpIngress {
    id: Arc<str>,
    listener_id: u32,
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
        let shared_sockmap = if xdp_config.engine_kind == XdpEngineKind::Sockmap {
            Some(get_or_create_sockmap(listener_id)?)
        } else {
            None
        };
        let xdp_listener = XdpListener::bind_kernel(xdp_config, shared_sockmap)?;
        let tcp_companion = match xdp_listener.config().engine_kind {
            XdpEngineKind::PassFilter | XdpEngineKind::Sockmap => Some(Arc::new(
                TcpIngress::bind_shard(tcp_binding, shard_id, addr_override)?,
            )),
            XdpEngineKind::AfXdp => None,
        };
        Ok(Self {
            id,
            listener_id,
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
        let xdp_listener = XdpListener::bind_kernel(xdp_config, None)?;
        let udp_companion = Some(Arc::new(UdpIngress::bind_shard(
            udp_binding,
            shard_id,
            addr_override,
        )?));
        Ok(Self {
            id,
            listener_id,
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
        tasks.spawn(async move {
            let _ = shutdown.changed().await;
            let stats = xdp_listener.stats();
            let sockmap_redirects = xdp_listener
                .sockmap()
                .map(|m| m.redirect_count())
                .unwrap_or(0);
            tracing::info!(
                listener_id = %id,
                engine = xdp_listener.config().engine_kind.as_str(),
                passed_pkts = stats.passed_pkts,
                action_pkts = stats.action_pkts,
                sockmap_redirects,
                "Detaching XDP TCP listener"
            );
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
        H: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let engine = self.xdp_listener.config().engine_kind;
        let local_addr = self.udp_companion.as_ref().map(|u| u.local_addr());
        if engine == XdpEngineKind::AfXdp {
            if let (Some(xsk), Some(udp_comp)) =
                (self.xdp_listener.take_xsk(), self.udp_companion.take())
            {
                let reply_sock = udp_comp.primary_socket();
                let id = self.id;
                let xdp_listener = self.xdp_listener;
                tasks.spawn(async move {
                    run_af_xdp_udp_loop(id, xdp_listener, xsk, reply_sock, shutdown, handler).await;
                });
            }
            return local_addr;
        }

        if let Some(udp_comp) = self.udp_companion.take() {
            UdpIngress::spawn_receive_loop(udp_comp, tasks, shutdown.clone(), handler);
        }
        let xdp_listener = self.xdp_listener;
        let id = self.id;
        tasks.spawn(async move {
            let _ = shutdown.changed().await;
            let stats = xdp_listener.stats();
            tracing::info!(
                listener_id = %id,
                engine = xdp_listener.config().engine_kind.as_str(),
                passed_pkts = stats.passed_pkts,
                action_pkts = stats.action_pkts,
                "Detaching XDP UDP listener"
            );
            drop(xdp_listener);
        });
        local_addr
    }
}

async fn run_af_xdp_udp_loop<H, Fut>(
    listener_id: Arc<str>,
    xdp_listener: XdpListener,
    xsk: XdpSocket,
    reply_sock: Arc<UdpSocket>,
    mut shutdown: watch::Receiver<bool>,
    handler: H,
) where
    H: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let queue_id = xsk.queue_id();
    // SAFETY: `XdpSocket` exclusively owns its `OwnedFd` for the entire lifetime of `AsyncFd`.
    let mut async_xsk =
        match unsafe { AsyncFd::register_with_interest(xsk, tokio::io::Interest::READABLE) } {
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
    tracing::info!(
        listener_id = %listener_id,
        queue_id,
        af_xdp_rx_pkts = rx_pkts,
        bpf_passed_pkts = stats.passed_pkts,
        bpf_redirect_pkts = stats.action_pkts,
        "Stopped AF_XDP UDP receive loop"
    );
    drop(async_xsk);
    drop(xdp_listener);
}
