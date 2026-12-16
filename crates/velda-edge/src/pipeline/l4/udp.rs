use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use rustc_hash::FxHashMap;
use velda_ingress::IngressUdpSocket;
use velda_sock::Datagram;

use crate::runtime::Runtime;
use crate::runtime::pipeline::L4UdpConfig;
use crate::upstream::RawUpstream;

#[derive(Debug, Clone)]
pub struct UdpSessionKey {
    pub listener_id: Arc<str>,
    pub client_ip: u128,
    pub client_port_be: u16,
    pub token: Option<u64>,
}

impl UdpSessionKey {
    #[inline]
    pub fn peer(listener_id: Arc<str>, client_ip: u128, client_port_be: u16) -> Self {
        Self {
            listener_id,
            client_ip,
            client_port_be,
            token: None,
        }
    }

    #[inline]
    pub fn token(listener_id: Arc<str>, client_ip: u128, client_port_be: u16, token: u64) -> Self {
        Self {
            listener_id,
            client_ip,
            client_port_be,
            token: Some(token),
        }
    }
}

impl PartialEq for UdpSessionKey {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.listener_id, &other.listener_id)
            || self.listener_id == other.listener_id)
            && match (self.token, other.token) {
                (Some(t1), Some(t2)) => t1 == t2,
                (None, None) => {
                    self.client_ip == other.client_ip && self.client_port_be == other.client_port_be
                }
                _ => false,
            }
    }
}

impl Eq for UdpSessionKey {}

impl Hash for UdpSessionKey {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.listener_id.hash(state);
        match self.token {
            Some(token) => {
                1u8.hash(state);
                token.hash(state);
            }
            None => {
                0u8.hash(state);
                self.client_ip.hash(state);
                self.client_port_be.hash(state);
            }
        }
    }
}

#[derive(Clone)]
struct UdpSessionEntry {
    sender: tokio::sync::mpsc::Sender<bytes::Bytes>,
    peer: Arc<parking_lot::RwLock<(u128, u16)>>,
}

impl UdpSessionEntry {
    #[inline]
    fn new(
        sender: tokio::sync::mpsc::Sender<bytes::Bytes>,
        peer_ip: u128,
        peer_port_be: u16,
    ) -> Self {
        Self {
            sender,
            peer: Arc::new(parking_lot::RwLock::new((peer_ip, peer_port_be))),
        }
    }

    #[inline]
    fn update_peer_if_changed(&self, new_ip: u128, new_port_be: u16) {
        let new_peer = (new_ip, new_port_be);
        if *self.peer.read() != new_peer {
            let mut lock = self.peer.write();
            if *lock != new_peer {
                *lock = new_peer;
            }
        }
    }
}

pub enum SessionAcquisition {
    Existing(tokio::sync::mpsc::Sender<bytes::Bytes>),
    Created {
        sender: tokio::sync::mpsc::Sender<bytes::Bytes>,
        rx: tokio::sync::mpsc::Receiver<bytes::Bytes>,
    },
    CapacityExceeded,
}

const UDP_SESSION_CHANNEL_CAPACITY: usize = 128;
const MIN_SESSION_SHARDS: usize = 4;
const MAX_SESSION_SHARDS: usize = 64;
const SESSIONS_PER_WORKER: usize = 16_384;
const MIN_GLOBAL_SESSIONS: usize = 16_384;
const MAX_GLOBAL_SESSIONS: usize = 131_072;

type UdpSessionShard = RwLock<FxHashMap<UdpSessionKey, UdpSessionEntry>>;

pub struct UdpSessionTable {
    shards: Box<[UdpSessionShard]>,
    hash_builder: RandomState,
    mask: usize,
    active_sessions: AtomicUsize,
    max_sessions: usize,
}

impl Default for UdpSessionTable {
    fn default() -> Self {
        Self::new()
    }
}

impl UdpSessionTable {
    pub fn new() -> Self {
        let count = velda_core::hardware::global_hardware_topology()
            .worker_threads
            .max(MIN_SESSION_SHARDS)
            .clamp(MIN_SESSION_SHARDS, MAX_SESSION_SHARDS)
            .next_power_of_two();
        let max_sessions = velda_core::hardware::global_hardware_topology()
            .worker_threads
            .max(MIN_SESSION_SHARDS)
            .saturating_mul(SESSIONS_PER_WORKER)
            .clamp(MIN_GLOBAL_SESSIONS, MAX_GLOBAL_SESSIONS);

        Self::with_capacity(count, max_sessions)
    }

    pub fn with_capacity(shards_count: usize, max_sessions: usize) -> Self {
        let count = shards_count.max(1).next_power_of_two();
        let shards = (0..count)
            .map(|_| RwLock::new(FxHashMap::default()))
            .collect::<Vec<_>>()
            .into_boxed_slice();

        Self {
            shards,
            hash_builder: RandomState::new(),
            mask: count - 1,
            active_sessions: AtomicUsize::new(0),
            max_sessions,
        }
    }

    #[inline]
    fn shard_for(&self, key: &UdpSessionKey) -> &UdpSessionShard {
        let idx = (self.hash_builder.hash_one(key) as usize) & self.mask;
        &self.shards[idx]
    }

    #[inline]
    pub fn max_sessions(&self) -> usize {
        self.max_sessions
    }

    pub fn get_or_create(&self, key: &UdpSessionKey, max_sessions: usize) -> SessionAcquisition {
        let shard = self.shard_for(key);
        let cap = max_sessions.min(self.max_sessions);

        if let Ok(guard) = shard.read() {
            if let Some(entry) = guard.get(key).filter(|e| !e.sender.is_closed()) {
                entry.update_peer_if_changed(key.client_ip, key.client_port_be);
                return SessionAcquisition::Existing(entry.sender.clone());
            }
            if !guard.contains_key(key) && self.active_sessions.load(Ordering::Acquire) >= cap {
                return SessionAcquisition::CapacityExceeded;
            }
        }

        let Ok(mut guard) = shard.write() else {
            return SessionAcquisition::CapacityExceeded;
        };

        if let Some(entry) = guard.get(key).filter(|e| !e.sender.is_closed()) {
            entry.update_peer_if_changed(key.client_ip, key.client_port_be);
            return SessionAcquisition::Existing(entry.sender.clone());
        }

        let is_new = !guard.contains_key(key);
        if is_new {
            if self.active_sessions.load(Ordering::Acquire) >= cap {
                return SessionAcquisition::CapacityExceeded;
            }
            self.active_sessions.fetch_add(1, Ordering::Release);
        }

        let (tx, rx) = tokio::sync::mpsc::channel(UDP_SESSION_CHANNEL_CAPACITY);
        let entry = UdpSessionEntry::new(tx.clone(), key.client_ip, key.client_port_be);
        guard.insert(key.clone(), entry);
        SessionAcquisition::Created { sender: tx, rx }
    }

    #[inline]
    pub fn try_forward(
        &self,
        key: &UdpSessionKey,
        client_ip: u128,
        client_port_be: u16,
        data: bytes::Bytes,
    ) -> Result<bool, bytes::Bytes> {
        let Ok(guard) = self.shard_for(key).read() else {
            return Err(data);
        };
        let Some(entry) = guard.get(key) else {
            return Err(data);
        };
        match entry.sender.try_send(data) {
            Ok(()) => {
                entry.update_peer_if_changed(client_ip, client_port_be);
                Ok(true)
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => Ok(false),
            Err(tokio::sync::mpsc::error::TrySendError::Closed(recovered)) => Err(recovered),
        }
    }

    pub fn get_sender(
        &self,
        key: &UdpSessionKey,
    ) -> Option<tokio::sync::mpsc::Sender<bytes::Bytes>> {
        let entry = self.shard_for(key).read().ok()?.get(key).cloned()?;
        if entry.sender.is_closed() {
            None
        } else {
            Some(entry.sender)
        }
    }

    pub fn get_peer(&self, key: &UdpSessionKey) -> Option<Arc<parking_lot::RwLock<(u128, u16)>>> {
        let entry = self.shard_for(key).read().ok()?.get(key).cloned()?;
        Some(entry.peer)
    }

    pub fn remove(&self, key: &UdpSessionKey) {
        let shard = self.shard_for(key);
        if let Ok(mut lock) = shard.write()
            && lock.remove(key).is_some()
        {
            self.active_sessions.fetch_sub(1, Ordering::Release);
        }
    }

    #[inline]
    pub fn active_session_count(&self) -> usize {
        self.active_sessions.load(Ordering::Acquire)
    }

    pub fn clear(&self) {
        for shard in self.shards.iter() {
            if let Ok(mut lock) = shard.write() {
                lock.clear();
            }
        }
        self.active_sessions.store(0, Ordering::Release);
    }
}

static GLOBAL_UDP_SESSIONS: OnceLock<UdpSessionTable> = OnceLock::new();

pub fn get_udp_session_table() -> &'static UdpSessionTable {
    GLOBAL_UDP_SESSIONS.get_or_init(UdpSessionTable::new)
}

pub(crate) async fn handle_l4_udp(
    listener_id: Arc<str>,
    socket: Arc<IngressUdpSocket>,
    datagram: Datagram,
    config: L4UdpConfig,
    rt: &Runtime,
) {
    let client_addr = velda_sock::raw_to_socket_addr(datagram.peer_ip, datagram.peer_port_be);
    let local_addr = velda_sock::raw_to_socket_addr(datagram.local_ip, datagram.local_port_be);
    let client_ip = client_addr.ip();
    let client_port = client_addr.port();

    if client_port == 0
        || client_ip.is_unspecified()
        || client_ip.is_multicast()
        || (match client_ip {
            std::net::IpAddr::V4(v4) => v4.is_broadcast(),
            std::net::IpAddr::V6(_) => false,
        })
        || client_addr == local_addr
    {
        tracing::trace!(peer = %client_addr, "Dropping invalid/bogon/loopback UDP datagram");
        return;
    }

    let overload_lvl = rt.overload.level();
    if overload_lvl.is_shedding() {
        velda_observability::global_metrics()
            .global()
            .connection_rejected();
        tracing::trace!(
            listener = %listener_id,
            peer = %client_addr,
            overload = ?overload_lvl,
            "Shedding L4 UDP datagram due to memory saturation"
        );
        return;
    }

    let initial_data = datagram.into_bytes();

    let Some(route) = rt.router.route_udp(velda_core::fnv1a_hash_32(&listener_id)) else {
        tracing::warn!(
            listener = %listener_id,
            peer = %client_addr,
            "No L4 UDP route configured for listener; dropping datagram"
        );
        return;
    };

    let (client_ip_u128, client_port_be) = velda_sock::socket_addr_to_raw(client_addr);
    let token = route.session_affinity.extract_token(&initial_data);
    let key = match token {
        Some(tok) => UdpSessionKey::token(listener_id, client_ip_u128, client_port_be, tok),
        None => UdpSessionKey::peer(listener_id, client_ip_u128, client_port_be),
    };
    let session_table = get_udp_session_table();

    let initial_data =
        match session_table.try_forward(&key, client_ip_u128, client_port_be, initial_data) {
            Ok(true) => return,
            Ok(false) => {
                tracing::trace!(
                    listener = %key.listener_id,
                    peer = %client_addr,
                    "UDP session buffer full; dropping datagram"
                );
                return;
            }
            Err(recovered) => recovered,
        };

    let Some(raw_upstream) = rt.upstreams.raw.get(route.upstream_id) else {
        tracing::error!(
            listener = %key.listener_id,
            route = %route.id,
            upstream = %route.upstream_id,
            peer = %client_addr,
            "No backend upstream available in Raw upstream table; dropping datagram"
        );
        return;
    };

    match raw_upstream.as_ref() {
        RawUpstream::Udp(upstream) => {
            super::pipe::udp_udp::serve(socket, upstream, key, initial_data, route, &config).await;
        }
        RawUpstream::Rdma(upstream) => {
            super::pipe::udp_rdma::serve(socket, upstream, key, initial_data, route, &config).await;
        }
        RawUpstream::Tcp(_) => {
            tracing::error!(
                listener = %key.listener_id,
                route = %route.id,
                upstream = %route.upstream_id,
                "Cannot forward UDP datagram to TCP raw upstream"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    #[test]
    fn session_table_lifecycle() {
        let table = UdpSessionTable::with_capacity(4, 2);
        let lo = velda_core::lut::ip::v4_to_u128(0x7F00_0001);
        let k1 = UdpSessionKey::peer(Arc::from("l1"), lo, 10001u16.to_be());
        let k2 = UdpSessionKey::peer(Arc::from("l1"), lo, 10002u16.to_be());
        let k3 = UdpSessionKey::peer(Arc::from("l1"), lo, 10003u16.to_be());
        assert_ne!(k1, k2);

        let SessionAcquisition::Created { rx: _rx1, .. } = table.get_or_create(&k1, 2) else {
            panic!("expected Created for k1");
        };
        assert!(matches!(
            table.get_or_create(&k2, 1),
            SessionAcquisition::CapacityExceeded
        ));
        let SessionAcquisition::Created { rx: _rx2, .. } = table.get_or_create(&k2, 2) else {
            panic!("expected Created for k2");
        };
        assert_eq!(table.active_session_count(), 2);
        assert!(matches!(
            table.get_or_create(&k3, 2),
            SessionAcquisition::CapacityExceeded
        ));
        assert!(matches!(
            table.get_or_create(&k1, 2),
            SessionAcquisition::Existing(_)
        ));

        table.remove(&k1);
        let SessionAcquisition::Created { rx: rx3, .. } = table.get_or_create(&k3, 2) else {
            panic!("expected Created for k3");
        };
        drop(rx3);
        assert!(matches!(
            table.get_or_create(&k3, 2),
            SessionAcquisition::Created { .. }
        ));
        assert_eq!(table.active_session_count(), 2);

        table.clear();
        assert_eq!(table.active_session_count(), 0);
    }

    #[test]
    fn token_session_migration() {
        let listener: Arc<str> = Arc::from("game");
        let (init_ip, init_port) =
            velda_sock::socket_addr_to_raw("192.168.1.50:41234".parse::<SocketAddr>().unwrap());
        let (mig_ip, mig_port) =
            velda_sock::socket_addr_to_raw("100.64.0.1:58999".parse::<SocketAddr>().unwrap());
        let ticket = 0xCAFEBABE_DEADBEEF;

        let k_init = UdpSessionKey::token(Arc::clone(&listener), init_ip, init_port, ticket);
        let k_mig = UdpSessionKey::token(Arc::clone(&listener), mig_ip, mig_port, ticket);
        assert_eq!(k_init, k_mig);

        let table = UdpSessionTable::with_capacity(4, 16);
        let SessionAcquisition::Created { rx, .. } = table.get_or_create(&k_init, 16) else {
            panic!("expected Created");
        };
        let peer_handle = table.get_peer(&k_init).unwrap();
        assert_eq!(*peer_handle.read(), (init_ip, init_port));

        assert_eq!(
            table.try_forward(&k_mig, mig_ip, mig_port, bytes::Bytes::from_static(b"hi")),
            Ok(true)
        );
        assert_eq!(*peer_handle.read(), (mig_ip, mig_port));
        assert_eq!(table.active_session_count(), 1);
        drop(rx);
    }
}
