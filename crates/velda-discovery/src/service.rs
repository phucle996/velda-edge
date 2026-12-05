use arc_swap::ArcSwap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::dns::{DnsResolverProvider, DnsServerProvider, DnsTransport};
use crate::endpoint::{Endpoint, EndpointSet};
use crate::scheduler::{
    ChangeCallback, DiscoveryScheduler, DnsDiscoveryTarget, DnsSrvDiscoveryTarget,
    global_discovery_scheduler,
};

#[derive(Debug, Clone)]
pub enum DiscoveryMode {
    Explicit(Vec<Endpoint>),
    Dns {
        host: String,
        port: u16,
        refresh_interval: Duration,
    },
    DnsSrv {
        service: String,
        refresh_interval: Duration,
    },
    Registry {
        service_id: String,
        initial_endpoints: Vec<Endpoint>,
    },
}

pub struct Discovery {
    current: ArcSwap<EndpointSet>,
    shutdown: AtomicBool,
    on_change: std::sync::Mutex<Option<ChangeCallback>>,
}

impl Discovery {
    pub fn new_explicit(endpoints: Vec<Endpoint>) -> Arc<Self> {
        let set = EndpointSet::new(endpoints, 1);
        Arc::new(Self {
            current: ArcSwap::from_pointee(set),
            shutdown: AtomicBool::new(false),
            on_change: std::sync::Mutex::new(None),
        })
    }

    pub fn from_mode<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        mode: DiscoveryMode,
        resolver: Option<Arc<DnsResolverProvider<S, T>>>,
    ) -> crate::error::Result<Arc<Self>> {
        match mode {
            DiscoveryMode::Explicit(endpoints) => Ok(Self::new_explicit(endpoints)),
            DiscoveryMode::Dns {
                host,
                port,
                refresh_interval,
            } => {
                let res =
                    resolver.ok_or_else(|| crate::error::DiscoveryError::DnsResolutionFailed {
                        host: host.clone(),
                        reason: "DNS resolver required for dynamic DNS mode".into(),
                    })?;
                Ok(Self::new_dns(host, port, refresh_interval, res))
            }
            DiscoveryMode::DnsSrv {
                service,
                refresh_interval,
            } => {
                let res =
                    resolver.ok_or_else(|| crate::error::DiscoveryError::DnsResolutionFailed {
                        host: service.clone(),
                        reason: "DNS resolver required for dynamic DNS SRV mode".into(),
                    })?;
                Ok(Self::new_dns_srv(service, refresh_interval, res))
            }
            DiscoveryMode::Registry {
                service_id: _,
                initial_endpoints,
            } => Ok(Self::new_explicit(initial_endpoints)),
        }
    }

    pub async fn from_mode_async<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        mode: DiscoveryMode,
        resolver: Option<Arc<DnsResolverProvider<S, T>>>,
    ) -> crate::error::Result<Arc<Self>> {
        match mode {
            DiscoveryMode::Explicit(endpoints) => Ok(Self::new_explicit(endpoints)),
            DiscoveryMode::Dns {
                host,
                port,
                refresh_interval,
            } => {
                let res =
                    resolver.ok_or_else(|| crate::error::DiscoveryError::DnsResolutionFailed {
                        host: host.clone(),
                        reason: "DNS resolver required for dynamic DNS mode".into(),
                    })?;
                Ok(Self::new_dns_eager(host, port, refresh_interval, res).await)
            }
            DiscoveryMode::DnsSrv {
                service,
                refresh_interval,
            } => {
                let res =
                    resolver.ok_or_else(|| crate::error::DiscoveryError::DnsResolutionFailed {
                        host: service.clone(),
                        reason: "DNS resolver required for dynamic DNS SRV mode".into(),
                    })?;
                Ok(Self::new_dns_srv_eager(service, refresh_interval, res).await)
            }
            DiscoveryMode::Registry {
                service_id: _,
                initial_endpoints,
            } => Ok(Self::new_explicit(initial_endpoints)),
        }
    }

    pub fn new_dns_with_initial<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        host: String,
        port: u16,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
        initial_endpoints: Vec<Endpoint>,
    ) -> Arc<Self> {
        Self::new_dns_scheduled(
            host,
            port,
            refresh_interval,
            resolver,
            initial_endpoints,
            global_discovery_scheduler(),
            None,
        )
    }

    pub fn new_dns_scheduled<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        host: String,
        port: u16,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
        initial_endpoints: Vec<Endpoint>,
        scheduler: &DiscoveryScheduler,
        on_change: Option<ChangeCallback>,
    ) -> Arc<Self> {
        let initial_gen = u64::from(!initial_endpoints.is_empty());
        let initial_set = if initial_endpoints.is_empty() {
            EndpointSet::empty()
        } else {
            EndpointSet::new(initial_endpoints, initial_gen)
        };

        let discovery = Arc::new(Self {
            current: ArcSwap::from_pointee(initial_set),
            shutdown: AtomicBool::new(false),
            on_change: std::sync::Mutex::new(None),
        });

        let target = Box::new(DnsDiscoveryTarget {
            host,
            port,
            resolver,
        });
        let initial_snap = discovery.current_endpoints();
        scheduler.register(
            &discovery,
            target,
            refresh_interval,
            initial_snap.all_endpoints(),
            initial_gen,
            on_change,
        );

        discovery
    }

    pub fn new_dns<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        host: String,
        port: u16,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
    ) -> Arc<Self> {
        Self::new_dns_with_initial(host, port, refresh_interval, resolver, Vec::new())
    }

    pub async fn new_dns_eager<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        host: String,
        port: u16,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
    ) -> Arc<Self> {
        Self::new_dns_eager_scheduled(
            host,
            port,
            refresh_interval,
            resolver,
            global_discovery_scheduler(),
            None,
        )
        .await
    }

    pub async fn new_dns_eager_scheduled<
        S: DnsServerProvider + 'static,
        T: DnsTransport + 'static,
    >(
        host: String,
        port: u16,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
        scheduler: &DiscoveryScheduler,
        on_change: Option<ChangeCallback>,
    ) -> Arc<Self> {
        let (initial_gen, initial_set) = match resolver.resolve(&host, port).await {
            Ok(endpoints) => (1, EndpointSet::new(endpoints, 1)),
            Err(e) => {
                tracing::warn!(
                    host = %host,
                    error = %e,
                    "Initial eager DNS discovery resolution failed; starting with empty set"
                );
                (0, EndpointSet::empty())
            }
        };

        let discovery = Arc::new(Self {
            current: ArcSwap::from_pointee(initial_set),
            shutdown: AtomicBool::new(false),
            on_change: std::sync::Mutex::new(None),
        });

        let target = Box::new(DnsDiscoveryTarget {
            host,
            port,
            resolver,
        });
        let initial_snap = discovery.current_endpoints();
        scheduler.register(
            &discovery,
            target,
            refresh_interval,
            initial_snap.all_endpoints(),
            initial_gen,
            on_change,
        );

        discovery
    }

    pub fn new_dns_srv<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        service: String,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
    ) -> Arc<Self> {
        let discovery = Arc::new(Self {
            current: ArcSwap::from_pointee(EndpointSet::empty()),
            shutdown: AtomicBool::new(false),
            on_change: std::sync::Mutex::new(None),
        });
        let target = Box::new(DnsSrvDiscoveryTarget { service, resolver });
        global_discovery_scheduler().register(&discovery, target, refresh_interval, &[], 0, None);
        discovery
    }

    pub async fn new_dns_srv_eager<S: DnsServerProvider + 'static, T: DnsTransport + 'static>(
        service: String,
        refresh_interval: Duration,
        resolver: Arc<DnsResolverProvider<S, T>>,
    ) -> Arc<Self> {
        let (initial_gen, initial_set) = match resolver.resolve_srv(&service).await {
            Ok(endpoints) => (1, EndpointSet::new(endpoints, 1)),
            Err(e) => {
                tracing::warn!(
                    service = %service,
                    error = %e,
                    "Initial eager DNS SRV resolution failed; starting with empty set"
                );
                (0, EndpointSet::empty())
            }
        };

        let discovery = Arc::new(Self {
            current: ArcSwap::from_pointee(initial_set),
            shutdown: AtomicBool::new(false),
            on_change: std::sync::Mutex::new(None),
        });
        let target = Box::new(DnsSrvDiscoveryTarget { service, resolver });
        let initial_snap = discovery.current_endpoints();
        global_discovery_scheduler().register(
            &discovery,
            target,
            refresh_interval,
            initial_snap.all_endpoints(),
            initial_gen,
            None,
        );
        discovery
    }

    pub fn set_on_change(&self, cb: ChangeCallback) {
        if let Ok(mut guard) = self.on_change.lock() {
            *guard = Some(cb);
        }
    }

    #[inline]
    pub fn current_endpoints(&self) -> Arc<EndpointSet> {
        self.current.load_full()
    }

    pub fn update_endpoints(&self, endpoints: Vec<Endpoint>, generation: u64) {
        let new_set = EndpointSet::new(endpoints, generation);
        let new_arc = Arc::new(new_set);
        let cb = self
            .on_change
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone));
        self.current.store(Arc::clone(&new_arc));
        if let Some(cb) = cb {
            cb(new_arc.all_endpoints(), generation);
        }
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    #[inline]
    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
    }
}
