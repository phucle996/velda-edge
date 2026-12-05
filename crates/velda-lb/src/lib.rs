use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

mod algorithm;
mod balancer;
mod context;
mod metrics;

pub use algorithm::*;
pub use balancer::LoadBalancer;
pub use context::SelectionContext;
pub use metrics::EndpointMetrics;
pub use velda_core::Endpoint;

thread_local! {
    static SHARD_ID: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[inline(always)]
pub(crate) fn current_shard_id() -> usize {
    SHARD_ID.with(|cell| {
        let mut id = cell.get();
        if id == usize::MAX {
            static NEXT_SHARD: AtomicUsize = AtomicUsize::new(0);
            id = NEXT_SHARD.fetch_add(1, Ordering::Relaxed);
            cell.set(id);
        }
        id
    })
}
