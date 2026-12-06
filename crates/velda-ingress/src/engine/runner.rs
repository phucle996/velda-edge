use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use super::reconcile::{reconcile_active_listeners, reconcile_active_listeners_shard};
use crate::binding::IngressBinding;
use crate::error::{IngressError, Result};
use crate::sock::{TcpIngress, UdpIngress};
use crate::xdp::XdpIngress;
use velda_sock::{Connection, Datagram, UdpSocket};

type ResolvedAddrMap = HashMap<String, (u128, u16)>;

#[derive(Clone, Debug)]
pub struct IngressHandle {
    reconcile_senders: Vec<mpsc::Sender<Vec<IngressBinding>>>,
}

impl IngressHandle {
    fn new(reconcile_tx: mpsc::Sender<Vec<IngressBinding>>) -> Self {
        Self {
            reconcile_senders: vec![reconcile_tx],
        }
    }

    fn with_senders(senders: Vec<mpsc::Sender<Vec<IngressBinding>>>) -> Self {
        Self {
            reconcile_senders: senders,
        }
    }

    pub async fn reconcile(&self, desired: Vec<IngressBinding>) -> Result<()> {
        for tx in &self.reconcile_senders {
            tx.send(desired.clone()).await.map_err(|_| {
                IngressError::Io(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "IngressEngine has terminated",
                ))
            })?;
        }
        Ok(())
    }
}

pub struct IngressEngine {
    initial_tcp: Vec<TcpIngress>,
    initial_udp: Vec<UdpIngress>,
    initial_bindings: Vec<IngressBinding>,
    reconcile_tx: mpsc::Sender<Vec<IngressBinding>>,
    reconcile_rx: mpsc::Receiver<Vec<IngressBinding>>,
}

impl Default for IngressEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl IngressEngine {
    pub fn new() -> Self {
        Self::with_reconcile_capacity(32)
    }

    pub fn with_reconcile_capacity(capacity: usize) -> Self {
        let (reconcile_tx, reconcile_rx) = mpsc::channel(capacity.max(1));
        Self {
            initial_tcp: Vec::new(),
            initial_udp: Vec::new(),
            initial_bindings: Vec::new(),
            reconcile_tx,
            reconcile_rx,
        }
    }

    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        let cfg = super::config::EngineConfig::for_topology(topo);
        Self::with_reconcile_capacity(cfg.reconcile_channel_capacity)
    }

    pub fn handle(&self) -> IngressHandle {
        IngressHandle::new(self.reconcile_tx.clone())
    }

    pub fn split_shards(
        self,
        shard_count: usize,
    ) -> (Vec<IngressBinding>, IngressHandle, Vec<ShardContext>) {
        let count = shard_count.max(1);
        let mut senders = Vec::with_capacity(count);
        let mut contexts = Vec::with_capacity(count);

        let (resolved_tx, resolved_rx) = watch::channel::<Option<ResolvedAddrMap>>(None);
        let resolved_publisher = Arc::new(resolved_tx);

        for shard_id in 0..count {
            let (tx, rx) = mpsc::channel(32);
            senders.push(tx);
            contexts.push(ShardContext {
                shard_id,
                total_shards: count,
                reconcile_rx: rx,
                resolved_publisher: Arc::clone(&resolved_publisher),
                resolved_subscriber: resolved_rx.clone(),
            });
        }

        let mut bindings = self.initial_bindings;
        for tcp in self.initial_tcp {
            bindings.push(IngressBinding::Tcp(tcp.binding().clone()));
        }
        for udp in self.initial_udp {
            bindings.push(IngressBinding::Udp(udp.binding().clone()));
        }

        (bindings, IngressHandle::with_senders(senders), contexts)
    }

    pub fn add_tcp_ingress(&mut self, ingress: TcpIngress) -> &mut Self {
        self.initial_tcp.push(ingress);
        self
    }

    pub fn add_udp_ingress(&mut self, ingress: UdpIngress) -> &mut Self {
        self.initial_udp.push(ingress);
        self
    }

    pub fn add_binding(&mut self, binding: IngressBinding) -> Result<()> {
        self.initial_bindings.push(binding);
        Ok(())
    }

    #[inline]
    pub fn tcp_listener_count(&self) -> usize {
        self.initial_tcp.len() + self.initial_bindings.iter().filter(|b| b.is_tcp()).count()
    }

    #[inline]
    pub fn udp_listener_count(&self) -> usize {
        self.initial_udp.len() + self.initial_bindings.iter().filter(|b| b.is_udp()).count()
    }

    pub async fn run<TcpD, UdpD, TcpH, UdpH, FutTcp, FutUdp>(
        mut self,
        mut shutdown: watch::Receiver<bool>,
        tcp_dispatcher: TcpD,
        udp_dispatcher: UdpD,
    ) -> Result<()>
    where
        TcpD: Fn(&str) -> TcpH + Send + Sync + Clone + 'static,
        TcpH: Fn(Connection) -> FutTcp + Send + Sync + Clone + 'static,
        FutTcp: std::future::Future<Output = ()> + Send + 'static,
        UdpD: Fn(&str) -> UdpH + Send + Sync + Clone + 'static,
        UdpH: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> FutUdp + Send + Sync + Clone + 'static,
        FutUdp: std::future::Future<Output = ()> + Send + 'static,
    {
        tracing::info!(
            tcp_listeners = self.initial_tcp.len(),
            udp_listeners = self.initial_udp.len(),
            bindings = self.initial_bindings.len(),
            "Starting Velda Ingress Engine"
        );

        let mut tasks = JoinSet::new();
        let mut active_listeners: HashMap<String, (IngressBinding, watch::Sender<bool>)> =
            HashMap::new();

        for ingress in self.initial_tcp {
            let binding = IngressBinding::Tcp(ingress.binding().clone());
            let id = binding.id().to_string();
            let (tx, rx) = watch::channel(false);
            TcpIngress::spawn_accept_loop(Arc::new(ingress), &mut tasks, rx, tcp_dispatcher(&id));
            active_listeners.insert(id, (binding, tx));
        }

        for ingress in self.initial_udp {
            let binding = IngressBinding::Udp(ingress.binding().clone());
            let id = binding.id().to_string();
            let (tx, rx) = watch::channel(false);
            UdpIngress::spawn_receive_loop(Arc::new(ingress), &mut tasks, rx, udp_dispatcher(&id));
            active_listeners.insert(id, (binding, tx));
        }

        if !self.initial_bindings.is_empty() {
            reconcile_active_listeners(
                &mut active_listeners,
                self.initial_bindings,
                &mut tasks,
                tcp_dispatcher.clone(),
                udp_dispatcher.clone(),
            );
        }

        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        tracing::info!("Ingress Engine received global shutdown; closing all listener sockets");
                        for (_, tx) in active_listeners.values() {
                            let _ = tx.send(true);
                        }
                        break;
                    }
                }
                Some(desired) = self.reconcile_rx.recv() => {
                    reconcile_active_listeners(
                        &mut active_listeners,
                        desired,
                        &mut tasks,
                        tcp_dispatcher.clone(),
                        udp_dispatcher.clone(),
                    );
                }
                Some(res) = tasks.join_next() => {
                    if let Err(e) = res {
                        tracing::error!(error = %e, "Listener task encountered join error");
                    }
                }
            }
        }

        while let Some(res) = tasks.join_next().await {
            if let Err(e) = res {
                tracing::error!(error = %e, "Listener task encountered error during shutdown");
            }
        }

        tracing::info!("Velda Ingress Engine stopped gracefully across all ports");
        Ok(())
    }
}

pub struct ShardContext {
    shard_id: usize,
    total_shards: usize,
    reconcile_rx: mpsc::Receiver<Vec<IngressBinding>>,
    resolved_publisher: Arc<watch::Sender<Option<ResolvedAddrMap>>>,
    resolved_subscriber: watch::Receiver<Option<ResolvedAddrMap>>,
}

pub async fn run_ingress_shard<TcpD, UdpD, TcpH, UdpH, FutTcp, FutUdp>(
    ctx: ShardContext,
    initial_bindings: Vec<IngressBinding>,
    mut shutdown: watch::Receiver<bool>,
    tcp_dispatcher: TcpD,
    udp_dispatcher: UdpD,
) -> Result<()>
where
    TcpD: Fn(&str) -> TcpH + Send + Sync + Clone + 'static,
    TcpH: Fn(Connection) -> FutTcp + Send + Sync + Clone + 'static,
    FutTcp: std::future::Future<Output = ()> + Send + 'static,
    UdpD: Fn(&str) -> UdpH + Send + Sync + Clone + 'static,
    UdpH: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> FutUdp + Send + Sync + Clone + 'static,
    FutUdp: std::future::Future<Output = ()> + Send + 'static,
{
    let shard_id = ctx.shard_id;
    let total_shards = ctx.total_shards;
    let resolved_publisher = ctx.resolved_publisher;
    let mut resolved_rx = ctx.resolved_subscriber;
    let mut reconcile_rx = ctx.reconcile_rx;

    let mut tasks = JoinSet::new();
    let mut active_listeners: HashMap<String, (IngressBinding, watch::Sender<bool>)> =
        HashMap::new();

    let mut overrides: ResolvedAddrMap = if shard_id == 0 {
        HashMap::with_capacity(initial_bindings.len())
    } else if let Some(ref map) = *resolved_rx.borrow() {
        map.clone()
    } else {
        resolved_rx
            .wait_for(|opt| opt.is_some())
            .await
            .map(|r| r.as_ref().unwrap().clone())
            .unwrap_or_default()
    };

    for binding in &initial_bindings {
        let id = binding.id().to_string();
        let addr_override = if shard_id == 0 {
            None
        } else {
            overrides.get(&id).copied()
        };

        let resolved_addr = match binding {
            IngressBinding::Tcp(tcp_binding) => {
                match TcpIngress::bind_shard(tcp_binding.clone(), shard_id, addr_override) {
                    Ok(ingress) => {
                        let local_addr = ingress.local_addr();
                        let (tx, rx) = watch::channel(false);
                        TcpIngress::spawn_accept_loop(
                            Arc::new(ingress),
                            &mut tasks,
                            rx,
                            tcp_dispatcher(&id),
                        );
                        active_listeners.insert(id.clone(), (binding.clone(), tx));
                        Some(local_addr)
                    }
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard failed to bind initial TCP listener shard"
                        );
                        None
                    }
                }
            }
            IngressBinding::Udp(udp_binding) => {
                match UdpIngress::bind_shard(udp_binding.clone(), shard_id, addr_override) {
                    Ok(ingress) => {
                        let local_addr = ingress.local_addr();
                        let (tx, rx) = watch::channel(false);
                        UdpIngress::spawn_receive_loop(
                            Arc::new(ingress),
                            &mut tasks,
                            rx,
                            udp_dispatcher(&id),
                        );
                        active_listeners.insert(id.clone(), (binding.clone(), tx));
                        Some(local_addr)
                    }
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard failed to bind initial UDP socket shard"
                        );
                        None
                    }
                }
            }
            IngressBinding::XdpTcp(tcp_binding, xdp_config) => {
                match XdpIngress::bind_tcp_shard(
                    tcp_binding.clone(),
                    xdp_config.clone(),
                    shard_id,
                    addr_override,
                ) {
                    Ok(ingress) => {
                        let (tx, rx) = watch::channel(false);
                        let local_addr = ingress.tcp_companion().map(|tcp_comp| {
                            let addr = tcp_comp.local_addr();
                            TcpIngress::spawn_accept_loop(
                                Arc::clone(tcp_comp),
                                &mut tasks,
                                rx,
                                tcp_dispatcher(&id),
                            );
                            addr
                        });
                        active_listeners.insert(id.clone(), (binding.clone(), tx));
                        local_addr
                    }
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard failed to bind initial XDP TCP listener shard"
                        );
                        None
                    }
                }
            }
            IngressBinding::XdpUdp(udp_binding, xdp_config) => {
                match XdpIngress::bind_udp_shard(
                    udp_binding.clone(),
                    xdp_config.clone(),
                    shard_id,
                    addr_override,
                ) {
                    Ok(ingress) => {
                        let (tx, rx) = watch::channel(false);
                        let local_addr = ingress.udp_companion().map(|udp_comp| {
                            let addr = udp_comp.local_addr();
                            UdpIngress::spawn_receive_loop(
                                Arc::clone(udp_comp),
                                &mut tasks,
                                rx,
                                udp_dispatcher(&id),
                            );
                            addr
                        });
                        active_listeners.insert(id.clone(), (binding.clone(), tx));
                        local_addr
                    }
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard failed to bind initial XDP UDP socket shard"
                        );
                        None
                    }
                }
            }
        };

        if shard_id == 0
            && let Some(addr) = resolved_addr
        {
            overrides.insert(id, addr);
        }
    }

    if shard_id == 0 {
        let _ = resolved_publisher.send(Some(overrides.clone()));
    }

    tracing::info!(
        shard = shard_id,
        total_shards,
        active = active_listeners.len(),
        "Ingress shard initialized and serving"
    );

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    tracing::info!(
                        shard = shard_id,
                        "Ingress shard received shutdown; closing listener sockets"
                    );
                    for (_, tx) in active_listeners.values() {
                        let _ = tx.send(true);
                    }
                    break;
                }
            }
            Some(desired) = reconcile_rx.recv() => {
                reconcile_active_listeners_shard(
                    shard_id,
                    &mut active_listeners,
                    desired,
                    &mut tasks,
                    &overrides,
                    &tcp_dispatcher,
                    &udp_dispatcher,
                );
            }
            Some(res) = tasks.join_next() => {
                if let Err(e) = res {
                    tracing::error!(
                        shard = shard_id,
                        error = %e,
                        "Ingress listener task encountered join error"
                    );
                }
            }
        }
    }

    while let Some(res) = tasks.join_next().await {
        if let Err(e) = res {
            tracing::error!(
                shard = shard_id,
                error = %e,
                "Ingress listener task error during shutdown"
            );
        }
    }

    tracing::info!(shard = shard_id, "Ingress shard stopped gracefully");
    Ok(())
}
