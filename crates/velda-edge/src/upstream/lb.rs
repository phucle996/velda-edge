use velda_core::Endpoint;
use velda_lb::{
    IpHash, LeastConnections, LoadBalancer, PowerOfTwoChoices, Random, RoundRobin,
    SelectionContext, WeightedRoundRobin,
};
use velda_upstream::Upstream;

pub enum LbAlgorithm {
    RoundRobin(RoundRobin),
    WeightedRoundRobin(WeightedRoundRobin),
    LeastConnections(LeastConnections),
    Random(Random),
    IpHash(IpHash),
    PowerOfTwoChoices(PowerOfTwoChoices),
}

impl std::fmt::Debug for LbAlgorithm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RoundRobin(_) => write!(f, "RoundRobin"),
            Self::WeightedRoundRobin(_) => write!(f, "WeightedRoundRobin"),
            Self::LeastConnections(_) => write!(f, "LeastConnections"),
            Self::Random(_) => write!(f, "Random"),
            Self::IpHash(_) => write!(f, "IpHash"),
            Self::PowerOfTwoChoices(_) => write!(f, "PowerOfTwoChoices"),
        }
    }
}

impl LoadBalancer for LbAlgorithm {
    #[inline]
    fn select_index(&self, endpoints: &[Endpoint], ctx: &SelectionContext<'_>) -> Option<usize> {
        match self {
            Self::RoundRobin(lb) => lb.select_index(endpoints, ctx),
            Self::WeightedRoundRobin(lb) => lb.select_index(endpoints, ctx),
            Self::LeastConnections(lb) => lb.select_index(endpoints, ctx),
            Self::Random(lb) => lb.select_index(endpoints, ctx),
            Self::IpHash(lb) => lb.select_index(endpoints, ctx),
            Self::PowerOfTwoChoices(lb) => lb.select_index(endpoints, ctx),
        }
    }
}

impl LbAlgorithm {
    pub fn from_name(name: &str) -> Self {
        Self::from_name_with_capacity(name, 0)
    }

    pub fn from_name_with_capacity(name: &str, endpoint_count: usize) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "least_connections" | "least_conn" => {
                Self::LeastConnections(LeastConnections::for_workload(endpoint_count))
            }
            "random" => Self::Random(Random::new()),
            "ip_hash" | "hash" => Self::IpHash(IpHash::new()),
            "weighted_round_robin" | "wrr" => {
                let workers = velda_core::hardware::global_hardware_topology().worker_threads;
                Self::WeightedRoundRobin(WeightedRoundRobin::for_workload(workers, endpoint_count))
            }
            "p2c" | "power_of_two_choices" => Self::PowerOfTwoChoices(PowerOfTwoChoices::new()),
            _ => Self::RoundRobin(RoundRobin::new()),
        }
    }
}

pub type EdgeUpstream = Upstream<LbAlgorithm>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lb_selection() {
        let endpoints = vec![
            Endpoint::from_v4([127, 0, 0, 1], 8081, 1),
            Endpoint::from_v4([127, 0, 0, 1], 8082, 1),
        ];

        for (name, expected_debug) in [
            ("round_robin", "RoundRobin"),
            ("least_connections", "LeastConnections"),
            ("random", "Random"),
            ("ip_hash", "IpHash"),
            ("weighted_round_robin", "WeightedRoundRobin"),
            ("p2c", "PowerOfTwoChoices"),
            ("unknown_algorithm", "RoundRobin"),
        ] {
            let lb = LbAlgorithm::from_name_with_capacity(name, endpoints.len());
            assert_eq!(format!("{lb:?}"), expected_debug);
            let idx = lb
                .select_index(&endpoints, &SelectionContext::NONE)
                .unwrap();
            assert!(idx < endpoints.len());
        }
    }
}
