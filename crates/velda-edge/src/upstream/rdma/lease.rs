use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use velda_connection_pool::{PoolManager, PoolableResource};
use velda_rdma::channel::{RdmaReadHalf, RdmaReceiver, RdmaSender, RdmaWriteHalf};
use velda_rdma::{RdmaChannel, RdmaStream};

#[derive(Clone)]
pub struct RdmaClientResource {
    pub channel: RdmaChannel,
    pub created_at: Instant,
    pub last_used_at: Instant,
}

impl PoolableResource for RdmaClientResource {
    fn is_healthy(&self) -> bool {
        self.channel.is_healthy()
    }

    fn close(&mut self) {
        self.channel.mark_broken();
    }

    fn created_at(&self) -> Instant {
        self.created_at
    }

    fn last_used_at(&self) -> Instant {
        self.last_used_at
    }

    fn touch(&mut self) {
        self.last_used_at = Instant::now();
    }

    fn touch_at(&mut self, now: Instant) {
        self.last_used_at = now;
    }
}

impl std::fmt::Debug for RdmaClientResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdmaClientResource")
            .field("created_at", &self.created_at)
            .finish()
    }
}

pub struct RdmaLease {
    pub(crate) channel: Option<RdmaChannel>,
    pub(crate) endpoint: (u128, u16),
    pub(crate) pool: Arc<PoolManager<(u128, u16), RdmaClientResource>>,
    pub(crate) reusable: AtomicBool,
    pub is_reused: bool,
    pub(crate) created_at: Instant,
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
                    created_at: self.created_at,
                    last_used_at: Instant::now(),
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

    pub fn new(
        channel: RdmaChannel,
        endpoint: (u128, u16),
        pool: Arc<PoolManager<(u128, u16), RdmaClientResource>>,
        is_reused: bool,
        created_at: Instant,
    ) -> Self {
        Self {
            channel: Some(channel),
            endpoint,
            pool,
            reusable: AtomicBool::new(true),
            is_reused,
            created_at,
        }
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

    pub fn into_stream(mut self) -> RdmaStream {
        let channel = self.channel.take().expect("RdmaLease channel missing");
        self.reusable.store(false, Ordering::Release);
        RdmaStream::new(channel)
    }

    pub fn into_split_stream(self) -> (RdmaReadHalf, RdmaWriteHalf) {
        self.into_stream().into_split()
    }
}
