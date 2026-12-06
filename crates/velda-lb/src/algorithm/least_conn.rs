use velda_core::Endpoint;

use crate::LoadBalancer;
use crate::context::SelectionContext;

#[derive(Debug, Clone, Copy, Default)]
pub struct LeastConnections;

impl LeastConnections {
    pub const fn new() -> Self {
        Self
    }

    pub const fn for_workload(_count: usize) -> Self {
        Self
    }
}

impl LoadBalancer for LeastConnections {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        if endpoints.is_empty() {
            return None;
        }

        if let Some(metrics) = ctx.metrics_slice {
            let limit = endpoints.len().min(metrics.len());
            if limit == 0 {
                return Some(0);
            }
            let mut best_idx = 0;
            let mut min_load = metrics[0].active_connections();
            for (i, m) in metrics[..limit].iter().enumerate().skip(1) {
                let load = m.active_connections();
                if load < min_load {
                    min_load = load;
                    best_idx = i;
                }
            }
            return Some(best_idx);
        }

        let Some(metrics_map) = ctx.metrics_map else {
            return Some(0);
        };

        let mut best_idx = 0;
        let mut min_load = metrics_map
            .get(&(endpoints[0].ip, endpoints[0].port_be))
            .map(|m| m.active_connections())
            .unwrap_or(0);

        for (i, ep) in endpoints.iter().enumerate().skip(1) {
            let load = metrics_map
                .get(&(ep.ip, ep.port_be))
                .map(|m| m.active_connections())
                .unwrap_or(0);

            if load < min_load {
                min_load = load;
                best_idx = i;
            }
        }

        Some(best_idx)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LeastRequests;

impl LeastRequests {
    pub const fn new() -> Self {
        Self
    }

    pub const fn for_workload(_count: usize) -> Self {
        Self
    }
}

impl LoadBalancer for LeastRequests {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        if endpoints.is_empty() {
            return None;
        }

        if let Some(metrics) = ctx.metrics_slice {
            let limit = endpoints.len().min(metrics.len());
            if limit == 0 {
                return Some(0);
            }
            let mut best_idx = 0;
            let mut min_inflight = metrics[0].inflight_requests();
            for (i, m) in metrics[..limit].iter().enumerate().skip(1) {
                let inflight = m.inflight_requests();
                if inflight < min_inflight {
                    min_inflight = inflight;
                    best_idx = i;
                }
            }
            return Some(best_idx);
        }

        let Some(metrics_map) = ctx.metrics_map else {
            return Some(0);
        };

        let mut best_idx = 0;
        let mut min_inflight = metrics_map
            .get(&(endpoints[0].ip, endpoints[0].port_be))
            .map(|m| m.inflight_requests())
            .unwrap_or(0);

        for (i, ep) in endpoints.iter().enumerate().skip(1) {
            let inflight = metrics_map
                .get(&(ep.ip, ep.port_be))
                .map(|m| m.inflight_requests())
                .unwrap_or(0);

            if inflight < min_inflight {
                min_inflight = inflight;
                best_idx = i;
            }
        }

        Some(best_idx)
    }
}

#[derive(Debug, Default)]
pub struct WeightedLeastRequests;

impl WeightedLeastRequests {
    pub const fn new() -> Self {
        Self
    }
}

impl LoadBalancer for WeightedLeastRequests {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        if endpoints.is_empty() {
            return None;
        }

        if let Some(metrics) = ctx.metrics_slice {
            let limit = endpoints.len().min(metrics.len());
            if limit == 0 {
                return Some(0);
            }
            let mut best_idx = 0;
            let mut min_inflight = metrics[0].inflight_requests() as u64;
            let mut min_weight = endpoints[0].weight.max(1) as u64;

            for i in 1..limit {
                let inflight = metrics[i].inflight_requests() as u64;
                let weight = endpoints[i].weight.max(1) as u64;
                if inflight * min_weight < min_inflight * weight {
                    min_inflight = inflight;
                    min_weight = weight;
                    best_idx = i;
                }
            }
            return Some(best_idx);
        }

        let Some(metrics_map) = ctx.metrics_map else {
            return Some(0);
        };

        let mut best_idx = 0;
        let mut min_inflight = metrics_map
            .get(&(endpoints[0].ip, endpoints[0].port_be))
            .map_or(0, |m| m.inflight_requests()) as u64;
        let mut min_weight = endpoints[0].weight.max(1) as u64;

        for (i, ep) in endpoints.iter().enumerate().skip(1) {
            let inflight = metrics_map
                .get(&(ep.ip, ep.port_be))
                .map_or(0, |m| m.inflight_requests()) as u64;
            let weight = ep.weight.max(1) as u64;
            if inflight * min_weight < min_inflight * weight {
                min_inflight = inflight;
                min_weight = weight;
                best_idx = i;
            }
        }

        Some(best_idx)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::metrics::EndpointMetrics;

    #[test]
    fn select_min_map() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let ep3 = Endpoint::from_v4([10, 0, 0, 3], 8080, 1);
        let endpoints = vec![ep1, ep2, ep3];

        let mut metrics = HashMap::new();
        let m1 = EndpointMetrics::new();
        let m2 = EndpointMetrics::new();
        let m3 = EndpointMetrics::new();

        m1.inc_active();
        m1.inc_active();
        m2.inc_active();
        m3.inc_active();
        m3.inc_active();
        m3.inc_active();

        metrics.insert((ep1.ip, ep1.port_be), m1);
        metrics.insert((ep2.ip, ep2.port_be), m2);
        metrics.insert((ep3.ip, ep3.port_be), m3);

        let ctx = SelectionContext::NONE.with_metrics(&metrics);
        let selected = LeastConnections::new().select(&endpoints, &ctx).unwrap();
        assert_eq!((selected.ip, selected.port_be), (ep2.ip, ep2.port_be));
    }

    #[test]
    fn select_min_slice() {
        let mut endpoints = Vec::new();
        let mut metrics = Vec::new();

        for i in 0..8 {
            endpoints.push(Endpoint::from_v4([10, 0, 0, (i + 1) as u8], 8080, 1));
            let m = EndpointMetrics::new();
            let load = if i == 5 { 1 } else { 10 + i as u32 };
            for _ in 0..load {
                m.inc_active();
            }
            metrics.push(m);
        }

        let ctx = SelectionContext::NONE.with_metrics_slice(&metrics);
        assert_eq!(
            LeastConnections::for_workload(8).select_index(&endpoints, &ctx),
            Some(5)
        );
        assert_eq!(
            LeastConnections::for_workload(3).select_index(&endpoints, &ctx),
            Some(5)
        );
    }
}
