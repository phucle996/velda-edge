use velda_core::Endpoint;

use super::random::fast_random_pair;
use crate::LoadBalancer;
use crate::context::SelectionContext;

#[derive(Debug, Default)]
pub struct PowerOfTwoChoices;

impl PowerOfTwoChoices {
    pub const fn new() -> Self {
        Self
    }
}

impl LoadBalancer for PowerOfTwoChoices {
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        let n = endpoints.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some(0);
        }

        let (r1, r2) = fast_random_pair(n);

        if let Some(metrics) = ctx.metrics_slice {
            let load1 = metrics.get(r1).map_or(0, |m| m.total_load() as u64);
            let load2 = metrics.get(r2).map_or(0, |m| m.total_load() as u64);
            let w1 = endpoints[r1].weight.max(1) as u64;
            let w2 = endpoints[r2].weight.max(1) as u64;
            return if load1 * w2 <= load2 * w1 {
                Some(r1)
            } else {
                Some(r2)
            };
        }

        let Some(metrics_map) = ctx.metrics_map else {
            return Some(r1);
        };

        let ep1 = &endpoints[r1];
        let ep2 = &endpoints[r2];

        let load1 = metrics_map
            .get(&(ep1.ip, ep1.port_be))
            .map_or(0, |m| m.total_load() as u64);
        let load2 = metrics_map
            .get(&(ep2.ip, ep2.port_be))
            .map_or(0, |m| m.total_load() as u64);
        let w1 = ep1.weight.max(1) as u64;
        let w2 = ep2.weight.max(1) as u64;

        if load1 * w2 <= load2 * w1 {
            Some(r1)
        } else {
            Some(r2)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::metrics::EndpointMetrics;

    #[test]
    fn prefers_lower_load() {
        let ep1 = Endpoint::from_v4([10, 0, 0, 1], 8080, 1);
        let ep2 = Endpoint::from_v4([10, 0, 0, 2], 8080, 1);
        let endpoints = vec![ep1, ep2];

        let mut metrics = HashMap::new();
        let m1 = EndpointMetrics::new();
        let m2 = EndpointMetrics::new();
        for _ in 0..100 {
            m1.inc_inflight();
        }
        metrics.insert((ep1.ip, ep1.port_be), m1);
        metrics.insert((ep2.ip, ep2.port_be), m2);

        let ctx = SelectionContext::NONE.with_metrics(&metrics);
        let balancer = PowerOfTwoChoices::new();
        for _ in 0..50 {
            let selected = balancer.select(&endpoints, &ctx).unwrap();
            assert_eq!((selected.ip, selected.port_be), (ep2.ip, ep2.port_be));
        }
    }
}
