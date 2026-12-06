use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use velda_connection_pool::{PoolManager, PoolableResource};
use velda_core::clock::coarse_millis;
use velda_rdma::RdmaChannel;
use velda_rdma::channel::{RdmaReceiver, RdmaSender};

#[derive(Clone)]
pub struct RdmaClientResource {
    pub channel: RdmaChannel,
    pub created_at_ms: u64,
    pub last_used_at_ms: u64,
}

impl PoolableResource for RdmaClientResource {
    fn is_healthy(&self) -> bool {
        self.channel.is_healthy()
    }

    fn close(&mut self) {
        self.channel.mark_broken();
    }

    fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    fn last_used_at_ms(&self) -> u64 {
        self.last_used_at_ms
    }

    fn touch(&mut self) {
        self.last_used_at_ms = coarse_millis();
    }

    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_at_ms = now_ms;
    }
}

impl std::fmt::Debug for RdmaClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdmaClientResource")
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

pub struct RdmaLease {
    pub(crate) channel: Option<RdmaChannel>,
    pub(crate) endpoint: (u128, u16),
    pub(crate) pool: Arc<PoolManager<(u128, u16), RdmaClientResource>>,
    pub(crate) reusable: AtomicBool,
    pub is_reused: bool,
    pub(crate) created_at_ms: u64,
}

impl Deref for RdmaLease {
    type Target = RdmaChannel;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.channel.as_ref().expect("RdmaLease channel missing")
    }
}

impl DerefMut for RdmaLease {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.channel.as_mut().expect("RdmaLease channel missing")
    }
}

impl Drop for RdmaLease {
    fn drop(&mut self) {
        if self.reusable.load(Ordering::Acquire)
            && let Some(channel) = self.channel.take()
        {
            if !channel.is_healthy() {
                return;
            }
            self.pool.release(
                &self.endpoint,
                RdmaClientResource {
                    channel,
                    created_at_ms: self.created_at_ms,
                    last_used_at_ms: coarse_millis(),
                },
                true,
                false,
            );
        }
    }
}

impl RdmaLease {
    #[inline(always)]
    pub fn endpoint(&self) -> (u128, u16) {
        self.endpoint
    }

    pub fn mark_broken(&self) {
        self.reusable.store(false, Ordering::Release);
    }

    pub fn split(&self) -> (RdmaSender, RdmaReceiver) {
        self.channel
            .as_ref()
            .expect("RdmaLease channel missing")
            .split()
    }
}
