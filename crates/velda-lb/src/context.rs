use std::collections::HashMap;

use crate::metrics::EndpointMetrics;

#[derive(Clone, Copy, Default)]
pub struct SelectionContext<'a> {
    pub hash_key: Option<u64>,
    pub client_ip: Option<u128>,
    pub hash_bytes: Option<&'a [u8]>,
    pub metrics_map: Option<&'a HashMap<(u128, u16), EndpointMetrics>>,
    pub metrics_slice: Option<&'a [EndpointMetrics]>,
    pub topology_version: Option<u64>,
}

impl<'a> SelectionContext<'a> {
    pub const NONE: Self = Self {
        hash_key: None,
        client_ip: None,
        hash_bytes: None,
        metrics_map: None,
        metrics_slice: None,
        topology_version: None,
    };

    #[inline]
    pub const fn with_hash(hash_key: u64) -> Self {
        Self {
            hash_key: Some(hash_key),
            ..Self::NONE
        }
    }

    #[inline]
    pub const fn with_client_ip(client_ip: u128) -> Self {
        Self {
            client_ip: Some(client_ip),
            ..Self::NONE
        }
    }

    #[inline]
    pub const fn with_hash_bytes(hash_bytes: &'a [u8]) -> Self {
        Self {
            hash_bytes: Some(hash_bytes),
            ..Self::NONE
        }
    }

    #[inline]
    pub fn with_metrics(mut self, metrics_map: &'a HashMap<(u128, u16), EndpointMetrics>) -> Self {
        self.metrics_map = Some(metrics_map);
        self
    }

    #[inline]
    pub fn with_metrics_slice(mut self, metrics_slice: &'a [EndpointMetrics]) -> Self {
        self.metrics_slice = Some(metrics_slice);
        self
    }

    #[inline]
    pub const fn with_topology_version(mut self, version: u64) -> Self {
        self.topology_version = Some(version);
        self
    }
}
