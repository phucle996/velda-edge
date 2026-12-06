use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crate::dns::normalize_host;

pub(crate) const DEFAULT_CACHE_CAPACITY: usize = 50_000;

fn evict_if_full<V>(
    map: &mut HashMap<String, V>,
    key: &str,
    max_capacity: usize,
    expires_at: impl Fn(&V) -> Instant,
) {
    if map.contains_key(key) || map.len() < max_capacity {
        return;
    }

    let now = Instant::now();
    let expired: Vec<String> = map
        .iter()
        .take(32)
        .filter(|(_, v)| expires_at(v) <= now)
        .map(|(k, _)| k.clone())
        .collect();

    for k in expired {
        map.remove(&k);
    }

    if map.len() >= max_capacity
        && let Some(first_key) = map.keys().next().cloned()
    {
        map.remove(&first_key);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheLookup {
    Hit(Arc<[IpAddr]>),
    NegativeHit,
    Miss,
}

#[derive(Debug, Clone)]
struct PositiveEntry {
    ips: Arc<[IpAddr]>,
    expires_at: Instant,
}

#[derive(Debug, Clone)]
struct NegativeEntry {
    expires_at: Instant,
}

#[derive(Debug)]
pub struct DnsCache {
    positive: RwLock<HashMap<String, PositiveEntry>>,
    negative: RwLock<HashMap<String, NegativeEntry>>,
    max_capacity: usize,
}

impl Default for DnsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DnsCache {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CACHE_CAPACITY)
    }

    pub fn with_capacity(max_capacity: usize) -> Self {
        Self {
            positive: RwLock::new(HashMap::new()),
            negative: RwLock::new(HashMap::new()),
            max_capacity,
        }
    }

    pub fn get(&self, host: &str) -> CacheLookup {
        let key = normalize_host(host);

        {
            let pos = self.positive.read().unwrap();
            if let Some(entry) = pos.get(key.as_ref())
                && entry.expires_at > Instant::now()
            {
                return CacheLookup::Hit(Arc::clone(&entry.ips));
            }
        }

        {
            let neg = self.negative.read().unwrap();
            if let Some(entry) = neg.get(key.as_ref())
                && entry.expires_at > Instant::now()
            {
                return CacheLookup::NegativeHit;
            }
        }

        CacheLookup::Miss
    }

    pub fn insert_positive(&self, host: &str, ips: Vec<IpAddr>, ttl: Duration) {
        self.insert_positive_arc(host, Arc::from(ips), ttl);
    }

    pub(crate) fn insert_positive_arc(&self, host: &str, ips: Arc<[IpAddr]>, ttl: Duration) {
        let key = normalize_host(host).into_owned();
        let expires_at = Instant::now() + ttl;

        self.negative.write().unwrap().remove(&key);

        let mut pos = self.positive.write().unwrap();
        evict_if_full(&mut pos, &key, self.max_capacity, |v| v.expires_at);
        pos.insert(key, PositiveEntry { ips, expires_at });
    }

    pub fn insert_negative(&self, host: &str, ttl: Duration) {
        let key = normalize_host(host).into_owned();
        let expires_at = Instant::now() + ttl;

        self.positive.write().unwrap().remove(&key);

        let mut neg = self.negative.write().unwrap();
        evict_if_full(&mut neg, &key, self.max_capacity, |v| v.expires_at);
        neg.insert(key, NegativeEntry { expires_at });
    }

    pub fn ttl_remaining(&self, host: &str) -> Option<Duration> {
        let key = normalize_host(host);
        let now = Instant::now();
        if let Some(e) = self.positive.read().unwrap().get(key.as_ref()) {
            return e.expires_at.checked_duration_since(now);
        }
        self.negative
            .read()
            .unwrap()
            .get(key.as_ref())
            .and_then(|e| e.expires_at.checked_duration_since(now))
    }

    pub fn sweep_expired(&self) {
        let now = Instant::now();
        self.positive
            .write()
            .unwrap()
            .retain(|_, v| v.expires_at > now);
        self.negative
            .write()
            .unwrap()
            .retain(|_, v| v.expires_at > now);
    }

    pub fn positive_len(&self) -> usize {
        self.positive.read().unwrap().len()
    }

    pub fn negative_len(&self) -> usize {
        self.negative.read().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_and_negative() {
        let cache = DnsCache::new();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();

        cache.insert_positive("api.local", vec![ip], Duration::from_secs(10));
        assert_eq!(cache.get("api.local"), CacheLookup::Hit(Arc::from([ip])));

        cache.insert_negative("bad.local", Duration::from_secs(10));
        assert_eq!(cache.get("bad.local"), CacheLookup::NegativeHit);
        assert_eq!(cache.get("unknown.local"), CacheLookup::Miss);
    }

    #[test]
    fn bounded_capacity() {
        let cache = DnsCache::with_capacity(3);

        cache.insert_positive(
            "host1.local",
            vec!["10.0.0.1".parse().unwrap()],
            Duration::from_secs(60),
        );
        cache.insert_positive(
            "host2.local",
            vec!["10.0.0.2".parse().unwrap()],
            Duration::from_secs(60),
        );
        cache.insert_positive(
            "host3.local",
            vec!["10.0.0.3".parse().unwrap()],
            Duration::from_secs(60),
        );
        assert_eq!(cache.positive_len(), 3);

        cache.insert_positive(
            "host4.local",
            vec!["10.0.0.4".parse().unwrap()],
            Duration::from_secs(60),
        );
        assert_eq!(cache.positive_len(), 3);
    }

    #[test]
    fn case_insensitive_lookup() {
        let cache = DnsCache::new();
        let ip: IpAddr = "10.0.0.1".parse().unwrap();

        cache.insert_positive("api.velda.io", vec![ip], Duration::from_secs(10));
        assert_eq!(cache.get("API.VELDA.IO"), CacheLookup::Hit(Arc::from([ip])));
        assert_eq!(cache.get("Api.Velda.Io"), CacheLookup::Hit(Arc::from([ip])));
        assert_eq!(cache.get("api.velda.io"), CacheLookup::Hit(Arc::from([ip])));

        let ip2: IpAddr = "10.0.0.2".parse().unwrap();
        cache.insert_positive("UPPER.SERVICE.LOCAL", vec![ip2], Duration::from_secs(10));
        assert_eq!(
            cache.get("upper.service.local"),
            CacheLookup::Hit(Arc::from([ip2]))
        );
        assert_eq!(
            cache.get("Upper.Service.Local"),
            CacheLookup::Hit(Arc::from([ip2]))
        );
    }
}
