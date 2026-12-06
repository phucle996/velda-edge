use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::multiplexed::MuxGroup;
use crate::pool::PoolManager;
use crate::resource::PoolableResource;

pub struct SequentialLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub resource: Option<R>,
    pub key: K,
    pub pool: Arc<PoolManager<K, R>>,
    pub is_draining: bool,
}

impl<K, R> fmt::Debug for SequentialLease<K, R>
where
    K: Eq + Clone + fmt::Debug,
    R: PoolableResource,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SequentialLease")
            .field("key", &self.key)
            .field("is_draining", &self.is_draining)
            .field("has_resource", &self.resource.is_some())
            .finish()
    }
}

impl<K, R> SequentialLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub fn new(resource: R, key: K, pool: Arc<PoolManager<K, R>>, is_draining: bool) -> Self {
        Self {
            resource: Some(resource),
            key,
            pool,
            is_draining,
        }
    }

    pub fn release(mut self, reusable: bool) {
        if let Some(res) = self.resource.take() {
            self.pool
                .release(&self.key, res, reusable, self.is_draining);
        }
    }

    pub fn into_inner(mut self) -> Option<R> {
        self.resource.take()
    }
}

impl<K, R> Deref for SequentialLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    type Target = R;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.resource.as_ref().unwrap()
    }
}

impl<K, R> DerefMut for SequentialLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.resource.as_mut().unwrap()
    }
}

impl<K, R> Drop for SequentialLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    fn drop(&mut self) {
        if let Some(res) = self.resource.take() {
            self.pool.release(&self.key, res, true, self.is_draining);
        }
    }
}

pub enum ExclusiveReturnTarget<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    None,
    Pool(Arc<PoolManager<K, R>>),
}

impl<K, R> fmt::Debug for ExclusiveReturnTarget<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => write!(f, "None"),
            Self::Pool(_) => write!(f, "Pool(..)"),
        }
    }
}

pub struct ExclusiveLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub resource: Option<R>,
    pub key: K,
    pub is_draining: bool,
    pub auto_close: bool,
    pub return_target: ExclusiveReturnTarget<K, R>,
}

impl<K, R> fmt::Debug for ExclusiveLease<K, R>
where
    K: Eq + Clone + fmt::Debug,
    R: PoolableResource,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExclusiveLease")
            .field("key", &self.key)
            .field("is_draining", &self.is_draining)
            .field("has_resource", &self.resource.is_some())
            .field("return_target", &self.return_target)
            .finish()
    }
}

impl<K, R> ExclusiveLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub fn new(resource: R, key: K, is_draining: bool) -> Self {
        Self {
            resource: Some(resource),
            key,
            is_draining,
            auto_close: true,
            return_target: ExclusiveReturnTarget::None,
        }
    }

    pub fn with_pool(resource: R, key: K, pool: Arc<PoolManager<K, R>>, is_draining: bool) -> Self {
        Self {
            resource: Some(resource),
            key,
            is_draining,
            auto_close: true,
            return_target: ExclusiveReturnTarget::Pool(pool),
        }
    }

    pub fn release(mut self, reusable: bool) {
        let Some(mut res) = self.resource.take() else {
            return;
        };
        if reusable
            && !self.is_draining
            && res.is_healthy()
            && let ExclusiveReturnTarget::Pool(pool) =
                std::mem::replace(&mut self.return_target, ExclusiveReturnTarget::None)
        {
            pool.release(&self.key, res, true, false);
            return;
        }
        res.close();
    }

    pub fn into_inner(mut self) -> Option<R> {
        self.resource.take()
    }
}

impl<K, R> Deref for ExclusiveLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    type Target = R;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.resource.as_ref().unwrap()
    }
}

impl<K, R> DerefMut for ExclusiveLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.resource.as_mut().unwrap()
    }
}

impl<K, R> Drop for ExclusiveLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    fn drop(&mut self) {
        let Some(mut res) = self.resource.take() else {
            return;
        };
        if !self.auto_close
            && !self.is_draining
            && let ExclusiveReturnTarget::Pool(pool) =
                std::mem::replace(&mut self.return_target, ExclusiveReturnTarget::None)
        {
            pool.release(&self.key, res, true, false);
            return;
        }
        res.close();
    }
}

pub struct StreamLease<R: PoolableResource> {
    pub(crate) group: Arc<MuxGroup<R>>,
    pub(crate) conn_idx: u8,
    pub(crate) stream_idx: u8,
}

impl<R: PoolableResource> fmt::Debug for StreamLease<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamLease")
            .field("conn_idx", &self.conn_idx)
            .field("stream_idx", &self.stream_idx)
            .field("connection_active_streams", &self.active_streams())
            .finish()
    }
}

impl<R: PoolableResource> StreamLease<R> {
    #[inline]
    pub fn conn_idx(&self) -> u8 {
        self.conn_idx
    }

    #[inline]
    pub fn stream_idx(&self) -> u8 {
        self.stream_idx
    }

    #[inline]
    pub fn active_streams(&self) -> u32 {
        self.group.active_streams(self.conn_idx as usize)
    }

    #[inline]
    pub fn mark_goaway(&self) {
        self.group.mark_goaway(self.conn_idx as usize);
    }
}

impl<R: PoolableResource> Deref for StreamLease<R> {
    type Target = R;

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.group.slot_resource(self.conn_idx as usize)
    }
}

impl<R: PoolableResource> Drop for StreamLease<R> {
    fn drop(&mut self) {
        self.group
            .release_stream(self.conn_idx as usize, self.stream_idx as usize);
    }
}

pub enum ConnectionLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    Sequential(SequentialLease<K, R>),
    Exclusive(ExclusiveLease<K, R>),
    Multiplexed(StreamLease<R>),
}

impl<K, R> fmt::Debug for ConnectionLease<K, R>
where
    K: Eq + Clone + fmt::Debug,
    R: PoolableResource,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sequential(l) => f
                .debug_tuple("ConnectionLease::Sequential")
                .field(l)
                .finish(),
            Self::Exclusive(l) => f
                .debug_tuple("ConnectionLease::Exclusive")
                .field(l)
                .finish(),
            Self::Multiplexed(l) => f
                .debug_tuple("ConnectionLease::Multiplexed")
                .field(l)
                .finish(),
        }
    }
}

impl<K, R> ConnectionLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    pub fn release(self, reusable: bool) {
        match self {
            Self::Sequential(l) => l.release(reusable),
            Self::Exclusive(l) => l.release(reusable),
            Self::Multiplexed(l) => {
                if !reusable {
                    l.mark_goaway();
                }
            }
        }
    }
}

impl<K, R> Deref for ConnectionLease<K, R>
where
    K: Eq + Clone,
    R: PoolableResource,
{
    type Target = R;

    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Sequential(l) => l.deref(),
            Self::Exclusive(l) => l.deref(),
            Self::Multiplexed(l) => l.deref(),
        }
    }
}
