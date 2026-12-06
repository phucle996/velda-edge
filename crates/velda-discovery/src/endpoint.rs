use std::collections::HashMap;

pub use velda_core::Endpoint;

#[derive(Debug, Clone)]
pub struct EndpointSet {
    endpoints: Vec<Endpoint>,
    by_addr: HashMap<(u128, u16), usize>,
    generation: u64,
}

impl EndpointSet {
    pub fn new(endpoints: Vec<Endpoint>, generation: u64) -> Self {
        let mut by_addr = HashMap::with_capacity(endpoints.len());
        for (idx, ep) in endpoints.iter().enumerate() {
            by_addr.insert((ep.ip, ep.port_be), idx);
        }
        Self {
            endpoints,
            by_addr,
            generation,
        }
    }

    pub fn empty() -> Self {
        Self {
            endpoints: Vec::new(),
            by_addr: HashMap::new(),
            generation: 0,
        }
    }

    #[inline]
    pub fn all_endpoints(&self) -> &[Endpoint] {
        &self.endpoints
    }

    #[inline]
    pub fn addresses(&self) -> impl Iterator<Item = (u128, u16)> + '_ {
        self.endpoints.iter().map(|ep| (ep.ip, ep.port_be))
    }

    #[inline]
    pub fn ips(&self) -> impl Iterator<Item = u128> + '_ {
        self.endpoints.iter().map(|ep| ep.ip)
    }

    #[inline]
    pub fn find_by_addr(&self, ip: u128, port_be: u16) -> Option<&Endpoint> {
        self.by_addr
            .get(&(ip, port_be))
            .map(|&idx| &self.endpoints[idx])
    }

    #[inline]
    pub fn contains_addr(&self, ip: u128, port_be: u16) -> bool {
        self.by_addr.contains_key(&(ip, port_be))
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.endpoints.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.endpoints.is_empty()
    }

    #[inline]
    pub fn generation(&self) -> u64 {
        self.generation
    }
}
