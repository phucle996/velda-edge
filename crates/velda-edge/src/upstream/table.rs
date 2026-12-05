use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::grpc::{GrpcRdmaUpstream, GrpcTcpUpstream, GrpcUdpUpstream};
use super::http::{Http1Upstream, Http2Upstream, Http3Upstream};
use super::raw::{TcpUpstream, UdpUpstream};
use super::rdma::RdmaUpstream;

pub struct SubUpstreamTable<T> {
    entries: Box<[Option<Arc<T>>]>,
}

impl<T> Clone for SubUpstreamTable<T> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
        }
    }
}

impl<T> Default for SubUpstreamTable<T> {
    fn default() -> Self {
        Self {
            entries: Box::new([]),
        }
    }
}

impl<T> std::fmt::Debug for SubUpstreamTable<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubUpstreamTable")
            .field("total_slots", &self.entries.len())
            .field("active_entries", &self.len())
            .finish()
    }
}

impl<T> SubUpstreamTable<T> {
    pub fn new(entries: FxHashMap<u16, Arc<T>>) -> Self {
        Self::from_map(entries)
    }

    pub fn from_map(map: FxHashMap<u16, Arc<T>>) -> Self {
        if map.is_empty() {
            return Self {
                entries: Box::new([]),
            };
        }
        let max_id = map.keys().map(|&k| k as usize).max().unwrap_or(0);
        let mut entries: Vec<Option<Arc<T>>> = (0..=max_id).map(|_| None).collect();
        for (k, v) in map {
            entries[k as usize] = Some(v);
        }
        Self {
            entries: entries.into_boxed_slice(),
        }
    }

    pub fn from_dense_slice(entries: Box<[Option<Arc<T>>]>) -> Self {
        Self { entries }
    }

    #[inline(always)]
    pub fn get(&self, id: u16) -> Option<&Arc<T>> {
        self.entries.get(id as usize)?.as_ref()
    }

    #[inline(always)]
    pub fn contains_key(&self, id: &u16) -> bool {
        self.get(*id).is_some()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.iter().filter(|e| e.is_some()).count()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(|e| e.is_none())
    }

    #[inline]
    pub fn values(&self) -> impl Iterator<Item = &Arc<T>> {
        self.entries.iter().filter_map(|e| e.as_ref())
    }
}

#[derive(Clone, Debug)]
pub enum RawUpstream {
    Tcp(Arc<TcpUpstream>),
    Udp(Arc<UdpUpstream>),
    Rdma(Arc<RdmaUpstream>),
}

impl RawUpstream {
    #[inline]
    pub fn as_tcp(&self) -> Option<&Arc<TcpUpstream>> {
        match self {
            Self::Tcp(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_udp(&self) -> Option<&Arc<UdpUpstream>> {
        match self {
            Self::Udp(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_rdma(&self) -> Option<&Arc<RdmaUpstream>> {
        match self {
            Self::Rdma(u) => Some(u),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum HttpUpstream {
    Http1(Arc<Http1Upstream>),
    Http2(Arc<Http2Upstream>),
    Http3(Arc<Http3Upstream>),
}

impl HttpUpstream {
    #[inline]
    pub fn id(&self) -> &str {
        match self {
            Self::Http1(u) => u.id(),
            Self::Http2(u) => u.id(),
            Self::Http3(u) => u.id(),
        }
    }

    #[inline]
    pub fn as_http1(&self) -> Option<&Arc<Http1Upstream>> {
        match self {
            Self::Http1(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_http2(&self) -> Option<&Arc<Http2Upstream>> {
        match self {
            Self::Http2(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_http3(&self) -> Option<&Arc<Http3Upstream>> {
        match self {
            Self::Http3(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn is_streaming(&self) -> bool {
        match self {
            Self::Http1(u) => u.strategy != velda_http1::strategy::Http1PipeStrategy::Buffered,
            Self::Http2(u) => u.strategy != velda_http2::strategy::Http2PipeStrategy::Buffered,
            Self::Http3(_) => false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GrpcUpstream {
    Tcp(Arc<GrpcTcpUpstream>),
    Udp(Arc<GrpcUdpUpstream>),
    Rdma(Arc<GrpcRdmaUpstream>),
}

impl GrpcUpstream {
    #[inline]
    pub fn as_tcp(&self) -> Option<&Arc<GrpcTcpUpstream>> {
        match self {
            Self::Tcp(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_udp(&self) -> Option<&Arc<GrpcUdpUpstream>> {
        match self {
            Self::Udp(u) => Some(u),
            _ => None,
        }
    }

    #[inline]
    pub fn as_rdma(&self) -> Option<&Arc<GrpcRdmaUpstream>> {
        match self {
            Self::Rdma(u) => Some(u),
            _ => None,
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct UpstreamTable {
    pub raw: Arc<SubUpstreamTable<RawUpstream>>,
    pub http: Arc<SubUpstreamTable<HttpUpstream>>,
    pub grpc: Arc<SubUpstreamTable<GrpcUpstream>>,
    pub rdma: Arc<SubUpstreamTable<RdmaUpstream>>,
}

impl UpstreamTable {
    #[inline]
    pub fn len(&self) -> usize {
        self.raw.len() + self.http.len() + self.grpc.len() + self.rdma.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get_raw(&self, id: u16) -> Option<&Arc<RawUpstream>> {
        self.raw.get(id)
    }

    #[inline]
    pub fn get_http(&self, id: u16) -> Option<&Arc<HttpUpstream>> {
        self.http.get(id)
    }

    #[inline]
    pub fn get_grpc(&self, id: u16) -> Option<&Arc<GrpcUpstream>> {
        self.grpc.get(id)
    }

    #[inline]
    pub fn get_rdma(&self, id: u16) -> Option<&Arc<RdmaUpstream>> {
        self.rdma.get(id)
    }

    pub async fn prewarm_lane(&self, lane: usize, driver_runtime: Option<&tokio::runtime::Handle>) {
        for http_up in self.http.values() {
            match http_up.as_ref() {
                HttpUpstream::Http1(u) => {
                    u.prewarm_lane(lane, 1).await;
                }
                HttpUpstream::Http2(u) => {
                    u.prewarm_lane(lane, &u.config, driver_runtime).await;
                }
                HttpUpstream::Http3(u) => {
                    u.prewarm_lane(lane, &u.config, driver_runtime).await;
                }
            }
        }
        for grpc_up in self.grpc.values() {
            match grpc_up.as_ref() {
                GrpcUpstream::Tcp(u) => {
                    let cfg = velda_grpc::config::GrpcConfig::default();
                    u.prewarm_lane(lane, &cfg, driver_runtime).await;
                }
                GrpcUpstream::Udp(u) => {
                    let cfg = velda_grpc::config::GrpcConfig::default();
                    u.prewarm_lane(lane, &cfg, driver_runtime).await;
                }
                GrpcUpstream::Rdma(u) => {
                    let cfg = velda_grpc::config::GrpcConfig::default();
                    u.prewarm_lane(lane, &cfg, driver_runtime).await;
                }
            }
        }
        for rdma_up in self.rdma.values() {
            rdma_up.prewarm_lane(lane, 1).await;
        }
    }

    pub async fn check_active_health(
        &self,
        lane: usize,
        seed: u32,
        heal_sock: Option<&tokio::net::UdpSocket>,
    ) {
        for http_up in self.http.values() {
            match http_up.as_ref() {
                HttpUpstream::Http1(u) => {
                    u.check_active_health(lane, seed).await;
                }
                HttpUpstream::Http2(u) => {
                    u.check_active_health(lane, seed).await;
                }
                HttpUpstream::Http3(u) => {
                    u.check_active_health(lane, seed).await;
                }
            }
        }
        for grpc_up in self.grpc.values() {
            match grpc_up.as_ref() {
                GrpcUpstream::Tcp(u) => {
                    u.check_active_health(lane, seed).await;
                }
                GrpcUpstream::Udp(u) => {
                    u.check_active_health(lane, seed).await;
                }
                GrpcUpstream::Rdma(_) => {}
            }
        }
        for raw_up in self.raw.values() {
            match raw_up.as_ref() {
                RawUpstream::Tcp(u) => {
                    u.check_active_health(lane).await;
                }
                RawUpstream::Udp(u) => {
                    u.check_active_health(lane, heal_sock).await;
                }
                RawUpstream::Rdma(_) => {}
            }
        }
    }
}
