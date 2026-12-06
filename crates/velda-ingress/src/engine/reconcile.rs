use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::binding::IngressBinding;
use crate::sock::{TcpIngress, UdpIngress};
use crate::xdp::XdpIngress;
use velda_sock::{Connection, Datagram, UdpSocket};
use velda_xdp::XdpEngineKind;

pub(super) fn reconcile_active_listeners<TcpD, UdpD, TcpH, UdpH, FutTcp, FutUdp>(
    active: &mut HashMap<String, (IngressBinding, watch::Sender<bool>)>,
    desired: Vec<IngressBinding>,
    tasks: &mut JoinSet<()>,
    tcp_dispatcher: TcpD,
    udp_dispatcher: UdpD,
) where
    TcpD: Fn(&str) -> TcpH + Send + Sync + Clone + 'static,
    TcpH: Fn(Connection) -> FutTcp + Send + Sync + Clone + 'static,
    FutTcp: std::future::Future<Output = ()> + Send + 'static,
    UdpD: Fn(&str) -> UdpH + Send + Sync + Clone + 'static,
    UdpH: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> FutUdp + Send + Sync + Clone + 'static,
    FutUdp: std::future::Future<Output = ()> + Send + 'static,
{
    for b in &desired {
        if let Some(xdp_cfg) = b.xdp()
            && let Err(err) = velda_xdp::probe::validate_xdp_config(xdp_cfg)
        {
            tracing::error!(
                listener_id = b.id(),
                error = %err,
                "Declarative Reconcile: Pre-flight XDP validation failed; aborting to preserve active LKG listeners"
            );
            return;
        }
    }

    let mut desired_map: HashMap<String, IngressBinding> = HashMap::with_capacity(desired.len());
    for b in desired {
        desired_map.insert(b.id().to_owned(), b);
    }

    active.retain(|id, (current_binding, tx)| {
        if desired_map.get(id) == Some(current_binding) {
            return true;
        }
        let (ip, port_be) = current_binding.addr();
        tracing::info!(
            listener_id = %id,
            addr = %velda_sock::format_raw_addr(ip, port_be),
            "Declarative Reconcile: Closing obsolete/modified listener"
        );
        let _ = tx.send(true);
        false
    });

    for (id, binding) in desired_map {
        let Entry::Vacant(e) = active.entry(id.clone()) else {
            continue;
        };

        match binding {
            IngressBinding::Tcp(ref tcp_binding) => {
                let ingress = match TcpIngress::bind(tcp_binding.clone()) {
                    Ok(i) => i,
                    Err(err) => {
                        tracing::error!(
                            listener_id = %id,
                            addr = %velda_sock::format_raw_addr(tcp_binding.ip, tcp_binding.port_be),
                            error = %err,
                            "Declarative Reconcile: Failed to bind TCP listener"
                        );
                        continue;
                    }
                };
                tracing::info!(
                    listener_id = %id,
                    addr = %velda_sock::format_raw_addr(tcp_binding.ip, tcp_binding.port_be),
                    shards = ingress.shard_count(),
                    "Declarative Reconcile: Bound new TCP listener shards"
                );
                let (tx, rx) = watch::channel(false);
                TcpIngress::spawn_accept_loop(Arc::new(ingress), tasks, rx, tcp_dispatcher(&id));
                e.insert((binding, tx));
            }
            IngressBinding::Udp(ref udp_binding) => {
                let ingress = match UdpIngress::bind(udp_binding.clone()) {
                    Ok(i) => i,
                    Err(err) => {
                        tracing::error!(
                            listener_id = %id,
                            addr = %velda_sock::format_raw_addr(udp_binding.ip, udp_binding.port_be),
                            error = %err,
                            "Declarative Reconcile: Failed to bind UDP socket"
                        );
                        continue;
                    }
                };
                tracing::info!(
                    listener_id = %id,
                    addr = %velda_sock::format_raw_addr(udp_binding.ip, udp_binding.port_be),
                    shards = ingress.shard_count(),
                    "Declarative Reconcile: Bound new UDP socket shards"
                );
                let (tx, rx) = watch::channel(false);
                UdpIngress::spawn_receive_loop(Arc::new(ingress), tasks, rx, udp_dispatcher(&id));
                e.insert((binding, tx));
            }
            IngressBinding::XdpTcp(ref tcp_binding, ref xdp_cfg) => {
                let xdp_listener = match velda_xdp::XdpListener::bind(xdp_cfg.clone()) {
                    Ok(l) => l,
                    Err(err) => {
                        tracing::error!(
                            listener_id = %id,
                            addr = %velda_sock::format_raw_addr(tcp_binding.ip, tcp_binding.port_be),
                            error = %err,
                            "Declarative Reconcile: Failed to bind XDP TCP listener"
                        );
                        continue;
                    }
                };
                let (tx, rx) = watch::channel(false);
                if matches!(
                    xdp_listener.config().engine_kind,
                    XdpEngineKind::PassFilter | XdpEngineKind::Sockmap
                ) {
                    let ingress = match TcpIngress::bind(tcp_binding.clone()) {
                        Ok(i) => i,
                        Err(err) => {
                            tracing::error!(
                                listener_id = %id,
                                addr = %velda_sock::format_raw_addr(tcp_binding.ip, tcp_binding.port_be),
                                error = %err,
                                "Declarative Reconcile: Failed to bind companion TCP listener for XDP"
                            );
                            continue;
                        }
                    };
                    tracing::info!(
                        listener_id = %id,
                        addr = %velda_sock::format_raw_addr(tcp_binding.ip, tcp_binding.port_be),
                        shards = ingress.shard_count(),
                        "Declarative Reconcile: Bound companion TCP listener for XDP"
                    );
                    TcpIngress::spawn_accept_loop(
                        Arc::new(ingress),
                        tasks,
                        rx,
                        tcp_dispatcher(&id),
                    );
                }
                e.insert((binding, tx));
            }
            IngressBinding::XdpUdp(ref udp_binding, ref xdp_cfg) => {
                let xdp_listener = match velda_xdp::XdpListener::bind(xdp_cfg.clone()) {
                    Ok(l) => l,
                    Err(err) => {
                        tracing::error!(
                            listener_id = %id,
                            addr = %velda_sock::format_raw_addr(udp_binding.ip, udp_binding.port_be),
                            error = %err,
                            "Declarative Reconcile: Failed to bind XDP UDP socket"
                        );
                        continue;
                    }
                };
                let (tx, rx) = watch::channel(false);
                if matches!(
                    xdp_listener.config().engine_kind,
                    XdpEngineKind::PassFilter | XdpEngineKind::Sockmap
                ) {
                    let ingress = match UdpIngress::bind(udp_binding.clone()) {
                        Ok(i) => i,
                        Err(err) => {
                            tracing::error!(
                                listener_id = %id,
                                addr = %velda_sock::format_raw_addr(udp_binding.ip, udp_binding.port_be),
                                error = %err,
                                "Declarative Reconcile: Failed to bind companion UDP socket for XDP"
                            );
                            continue;
                        }
                    };
                    tracing::info!(
                        listener_id = %id,
                        addr = %velda_sock::format_raw_addr(udp_binding.ip, udp_binding.port_be),
                        shards = ingress.shard_count(),
                        "Declarative Reconcile: Bound companion UDP socket for XDP"
                    );
                    UdpIngress::spawn_receive_loop(
                        Arc::new(ingress),
                        tasks,
                        rx,
                        udp_dispatcher(&id),
                    );
                }
                e.insert((binding, tx));
            }
        }
    }
}

pub(super) fn reconcile_active_listeners_shard<TcpD, UdpD, TcpH, UdpH, FutTcp, FutUdp>(
    shard_id: usize,
    active: &mut HashMap<String, (IngressBinding, watch::Sender<bool>)>,
    desired: Vec<IngressBinding>,
    tasks: &mut JoinSet<()>,
    overrides: &HashMap<String, (u128, u16)>,
    tcp_dispatcher: &TcpD,
    udp_dispatcher: &UdpD,
) where
    TcpD: Fn(&str) -> TcpH + Send + Sync + Clone + 'static,
    TcpH: Fn(Connection) -> FutTcp + Send + Sync + Clone + 'static,
    FutTcp: std::future::Future<Output = ()> + Send + 'static,
    UdpD: Fn(&str) -> UdpH + Send + Sync + Clone + 'static,
    UdpH: Fn(Arc<str>, Arc<UdpSocket>, Datagram) -> FutUdp + Send + Sync + Clone + 'static,
    FutUdp: std::future::Future<Output = ()> + Send + 'static,
{
    for b in &desired {
        if let Some(xdp_cfg) = b.xdp()
            && let Err(err) = velda_xdp::probe::validate_xdp_config(xdp_cfg)
        {
            tracing::error!(
                shard = shard_id,
                listener_id = b.id(),
                error = %err,
                "Shard Reconcile: Pre-flight XDP validation failed; aborting to preserve active LKG listeners"
            );
            return;
        }
    }

    let mut desired_map: HashMap<String, IngressBinding> = HashMap::with_capacity(desired.len());
    for b in desired {
        desired_map.insert(b.id().to_owned(), b);
    }

    active.retain(|id, (current_binding, tx)| {
        if desired_map.get(id) == Some(current_binding) {
            return true;
        }
        tracing::info!(
            shard = shard_id,
            listener_id = %id,
            "Shard Reconcile: Closing obsolete listener shard"
        );
        let _ = tx.send(true);
        false
    });

    for (id, binding) in desired_map {
        let Entry::Vacant(e) = active.entry(id.clone()) else {
            continue;
        };
        let addr_override = overrides.get(&id).copied();

        match binding {
            IngressBinding::Tcp(ref tcp_binding) => {
                let ingress =
                    match TcpIngress::bind_shard(tcp_binding.clone(), shard_id, addr_override) {
                        Ok(i) => i,
                        Err(err) => {
                            tracing::error!(
                                shard = shard_id,
                                listener_id = %id,
                                error = %err,
                                "Shard Reconcile: Failed to bind TCP listener shard"
                            );
                            continue;
                        }
                    };
                let (ip, port_be) = ingress.local_addr();
                tracing::info!(
                    shard = shard_id,
                    listener_id = %id,
                    addr = %velda_sock::format_raw_addr(ip, port_be),
                    "Shard Reconcile: Bound new TCP listener shard"
                );
                let (tx, rx) = watch::channel(false);
                TcpIngress::spawn_accept_loop(Arc::new(ingress), tasks, rx, tcp_dispatcher(&id));
                e.insert((binding, tx));
            }
            IngressBinding::Udp(ref udp_binding) => {
                let ingress =
                    match UdpIngress::bind_shard(udp_binding.clone(), shard_id, addr_override) {
                        Ok(i) => i,
                        Err(err) => {
                            tracing::error!(
                                shard = shard_id,
                                listener_id = %id,
                                error = %err,
                                "Shard Reconcile: Failed to bind UDP socket shard"
                            );
                            continue;
                        }
                    };
                let (ip, port_be) = ingress.local_addr();
                tracing::info!(
                    shard = shard_id,
                    listener_id = %id,
                    addr = %velda_sock::format_raw_addr(ip, port_be),
                    "Shard Reconcile: Bound new UDP socket shard"
                );
                let (tx, rx) = watch::channel(false);
                UdpIngress::spawn_receive_loop(Arc::new(ingress), tasks, rx, udp_dispatcher(&id));
                e.insert((binding, tx));
            }
            IngressBinding::XdpTcp(ref tcp_binding, ref xdp_config) => {
                let ingress = match XdpIngress::bind_tcp_shard(
                    tcp_binding.clone(),
                    xdp_config.clone(),
                    shard_id,
                    addr_override,
                ) {
                    Ok(i) => i,
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard Reconcile: Failed to bind XDP TCP listener shard"
                        );
                        continue;
                    }
                };
                let (tx, rx) = watch::channel(false);
                if let Some(tcp_comp) = ingress.tcp_companion() {
                    TcpIngress::spawn_accept_loop(
                        Arc::clone(tcp_comp),
                        tasks,
                        rx,
                        tcp_dispatcher(&id),
                    );
                }
                e.insert((binding, tx));
            }
            IngressBinding::XdpUdp(ref udp_binding, ref xdp_config) => {
                let ingress = match XdpIngress::bind_udp_shard(
                    udp_binding.clone(),
                    xdp_config.clone(),
                    shard_id,
                    addr_override,
                ) {
                    Ok(i) => i,
                    Err(err) => {
                        tracing::error!(
                            shard = shard_id,
                            listener_id = %id,
                            error = %err,
                            "Shard Reconcile: Failed to bind XDP UDP listener shard"
                        );
                        continue;
                    }
                };
                let (tx, rx) = watch::channel(false);
                if let Some(udp_comp) = ingress.udp_companion() {
                    UdpIngress::spawn_receive_loop(
                        Arc::clone(udp_comp),
                        tasks,
                        rx,
                        udp_dispatcher(&id),
                    );
                }
                e.insert((binding, tx));
            }
        }
    }
}
