use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use crate::dns::{DnsResolverProvider, DnsServerProvider, DnsTransport};
use crate::endpoint::Endpoint;
use crate::service::Discovery;

pub type ChangeCallback = Arc<dyn Fn(&[Endpoint], u64) + Send + Sync>;

pub trait DiscoveryTarget: Send + Sync {
    fn resolve<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = crate::error::Result<Vec<Endpoint>>> + Send + 'a>>;

    fn ttl_remaining(&self) -> Option<Duration>;

    fn label(&self) -> &str;
}

pub struct DnsDiscoveryTarget<S: DnsServerProvider, T: DnsTransport> {
    pub host: String,
    pub port: u16,
    pub resolver: Arc<DnsResolverProvider<S, T>>,
}

impl<S: DnsServerProvider + 'static, T: DnsTransport + 'static> DiscoveryTarget
    for DnsDiscoveryTarget<S, T>
{
    fn resolve<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = crate::error::Result<Vec<Endpoint>>> + Send + 'a>> {
        Box::pin(async move { self.resolver.resolve(&self.host, self.port).await })
    }

    fn ttl_remaining(&self) -> Option<Duration> {
        self.resolver.cache().ttl_remaining(&self.host)
    }

    fn label(&self) -> &str {
        &self.host
    }
}

pub struct DnsSrvDiscoveryTarget<S: DnsServerProvider, T: DnsTransport> {
    pub service: String,
    pub resolver: Arc<DnsResolverProvider<S, T>>,
}

impl<S: DnsServerProvider + 'static, T: DnsTransport + 'static> DiscoveryTarget
    for DnsSrvDiscoveryTarget<S, T>
{
    fn resolve<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = crate::error::Result<Vec<Endpoint>>> + Send + 'a>> {
        Box::pin(async move { self.resolver.resolve_srv(&self.service).await })
    }

    fn ttl_remaining(&self) -> Option<Duration> {
        None
    }

    fn label(&self) -> &str {
        &self.service
    }
}

struct ScheduledEntry {
    discovery: Weak<Discovery>,
    target: Box<dyn DiscoveryTarget>,
    refresh_interval_secs: u64,
    next_tick_sec: u64,
    published: Vec<Endpoint>,
    generation: u64,
    on_change: Option<ChangeCallback>,
}

pub struct DiscoveryScheduler {
    pending: std::sync::Mutex<Vec<ScheduledEntry>>,
    entries: tokio::sync::Mutex<Vec<ScheduledEntry>>,
}

impl Default for DiscoveryScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscoveryScheduler {
    pub fn new() -> Self {
        Self {
            pending: std::sync::Mutex::new(Vec::new()),
            entries: tokio::sync::Mutex::new(Vec::new()),
        }
    }

    pub fn register(
        &self,
        discovery: &Arc<Discovery>,
        target: Box<dyn DiscoveryTarget>,
        refresh_interval: Duration,
        initial_endpoints: &[Endpoint],
        initial_gen: u64,
        on_change: Option<ChangeCallback>,
    ) {
        let mut published = initial_endpoints.to_vec();
        published.sort_unstable();

        let refresh_interval_secs = refresh_interval.as_secs().max(1);
        let next_tick_sec = if initial_endpoints.is_empty() {
            0
        } else {
            let now = velda_core::clock::coarse_sec();
            let base = target.ttl_remaining().map_or(refresh_interval_secs, |d| {
                d.as_secs().clamp(1, refresh_interval_secs)
            });
            now + base
        };

        let entry = ScheduledEntry {
            discovery: Arc::downgrade(discovery),
            target,
            refresh_interval_secs,
            next_tick_sec,
            published,
            generation: initial_gen,
            on_change,
        };

        if let Ok(mut pending) = self.pending.lock() {
            pending.push(entry);
        }
    }

    pub async fn len(&self) -> usize {
        let pending_len = self.pending.lock().map(|p| p.len()).unwrap_or(0);
        let entries = self.entries.lock().await;
        entries.len() + pending_len
    }

    pub async fn is_empty(&self) -> bool {
        self.len().await == 0
    }

    pub async fn tick(&self) {
        self.tick_at(velda_core::clock::coarse_sec()).await;
    }

    pub async fn tick_at(&self, now_sec: u64) {
        let mut entries = self.entries.lock().await;

        if let Ok(mut pending) = self.pending.lock()
            && !pending.is_empty()
        {
            entries.append(&mut *pending);
        }

        entries.retain(|entry| entry.discovery.upgrade().is_some_and(|d| !d.is_shutdown()));

        for (idx, entry) in entries.iter_mut().enumerate() {
            if now_sec < entry.next_tick_sec {
                continue;
            }

            let Some(disc) = entry.discovery.upgrade() else {
                continue;
            };
            if disc.is_shutdown() {
                continue;
            }

            match entry.target.resolve().await {
                Ok(mut new_endpoints) => {
                    new_endpoints.sort_unstable();
                    if new_endpoints.as_slice() != entry.published.as_slice() {
                        entry.published.clear();
                        entry.published.extend_from_slice(&new_endpoints);
                        entry.generation += 1;
                        disc.update_endpoints(new_endpoints, entry.generation);
                        if let Some(ref cb) = entry.on_change {
                            cb(&entry.published, entry.generation);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        target = %entry.target.label(),
                        error = %e,
                        "Background discovery refresh failed; retaining Last-Known-Good endpoints"
                    );
                }
            }

            let ttl_secs = entry
                .target
                .ttl_remaining()
                .map_or(entry.refresh_interval_secs, |t| {
                    t.as_secs().clamp(1, entry.refresh_interval_secs)
                });
            let max_jitter = (ttl_secs / 4).max(1);
            let jitter = now_sec
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(idx as u64)
                % max_jitter;
            entry.next_tick_sec = now_sec.saturating_add(ttl_secs).saturating_add(jitter);
        }
    }
}

static GLOBAL_DISCOVERY_SCHEDULER: OnceLock<Arc<DiscoveryScheduler>> = OnceLock::new();

#[inline]
pub fn global_discovery_scheduler() -> &'static Arc<DiscoveryScheduler> {
    GLOBAL_DISCOVERY_SCHEDULER.get_or_init(|| Arc::new(DiscoveryScheduler::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    struct MockTarget {
        endpoints: Arc<std::sync::Mutex<Vec<Endpoint>>>,
    }

    impl DiscoveryTarget for MockTarget {
        fn resolve<'a>(
            &'a self,
        ) -> Pin<Box<dyn Future<Output = crate::error::Result<Vec<Endpoint>>> + Send + 'a>>
        {
            let eps = self.endpoints.lock().unwrap().clone();
            Box::pin(async move { Ok(eps) })
        }

        fn ttl_remaining(&self) -> Option<Duration> {
            None
        }

        fn label(&self) -> &str {
            "mock-service"
        }
    }

    #[tokio::test]
    async fn scheduler_skip_unchanged() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep3 = Endpoint::from_v4([10, 0, 0, 3], 8080, 1);

        let shared = Arc::new(std::sync::Mutex::new(vec![ep1, ep2]));
        let discovery = Discovery::new_explicit(vec![ep1, ep2]);

        let cb_calls = Arc::new(AtomicUsize::new(0));
        let last_gen = Arc::new(AtomicU64::new(0));
        let cb_calls_c = Arc::clone(&cb_calls);
        let last_gen_c = Arc::clone(&last_gen);

        let scheduler = DiscoveryScheduler::new();
        scheduler.register(
            &discovery,
            Box::new(MockTarget {
                endpoints: Arc::clone(&shared),
            }),
            Duration::from_secs(5),
            &[ep1, ep2],
            1,
            Some(Arc::new(move |_eps, generation| {
                cb_calls_c.fetch_add(1, Ordering::Relaxed);
                last_gen_c.store(generation, Ordering::Relaxed);
            })),
        );

        let base = velda_core::clock::coarse_sec();

        *shared.lock().unwrap() = vec![ep2, ep1];
        scheduler.tick_at(base + 100).await;
        assert_eq!(cb_calls.load(Ordering::Relaxed), 0);

        scheduler.tick_at(base + 1_000).await;
        assert_eq!(cb_calls.load(Ordering::Relaxed), 0);

        *shared.lock().unwrap() = vec![ep1, ep3];
        scheduler.tick_at(base + 10_000).await;
        assert_eq!(cb_calls.load(Ordering::Relaxed), 1);
        assert_eq!(last_gen.load(Ordering::Relaxed), 2);
    }
}
