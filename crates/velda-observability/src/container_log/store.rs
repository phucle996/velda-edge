use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll, Waker};

use crate::metrics::{MAX_METRIC_WORKERS, current_worker_lane};

use super::pool::{
    CONTAINER_LOG_DEFAULT_BATCH_BYTES, CONTAINER_LOG_SUBPOOL_BATCHES, ContainerLogBatch,
    ContainerLogBatchPool,
};
use super::ring::{DEFAULT_CONTAINER_LOG_RING_BYTES, SpscContainerLogRing};

pub const DEFAULT_CONTAINER_LOG_TRIGGER_THRESHOLD: usize = 16;

struct SubscriberQueueState {
    queue: VecDeque<ContainerLogBatch>,
    waker: Option<Waker>,
}

struct SubscriberInner {
    id: u64,
    max_batches: usize,
    trigger_batches: usize,
    state: Mutex<SubscriberQueueState>,
    dropped_batches: AtomicU64,
}

pub struct ContainerLogThresholdFuture<'a> {
    inner: &'a SubscriberInner,
    threshold: usize,
}

impl Future for ContainerLogThresholdFuture<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.inner.state.lock().unwrap();
        if state.queue.len() >= self.threshold {
            state.waker = None;
            Poll::Ready(())
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

pub struct ContainerLogSubscriber {
    inner: Arc<SubscriberInner>,
    store: Arc<ContainerLogStore>,
}

impl ContainerLogSubscriber {
    pub fn try_recv_batch(&self) -> Option<ContainerLogBatch> {
        self.inner.state.lock().unwrap().queue.pop_front()
    }

    pub fn drain_batches(&self, max_batches: usize) -> Vec<ContainerLogBatch> {
        let mut guard = self.inner.state.lock().unwrap();
        let take = guard.queue.len().min(max_batches);
        let mut out = Vec::with_capacity(take);
        for _ in 0..take {
            if let Some(b) = guard.queue.pop_front() {
                out.push(b);
            }
        }
        out
    }

    #[inline]
    pub fn wait_for_batch_threshold(&self) -> ContainerLogThresholdFuture<'_> {
        ContainerLogThresholdFuture {
            inner: &self.inner,
            threshold: self.inner.trigger_batches,
        }
    }

    #[inline]
    pub fn dropped_batches(&self) -> u64 {
        self.inner.dropped_batches.load(Ordering::Relaxed)
    }
}

impl Drop for ContainerLogSubscriber {
    fn drop(&mut self) {
        let mut subs = self.store.subscribers.lock().unwrap();
        subs.retain(|s| s.id != self.inner.id);
        self.store
            .active_subscriber_count
            .store(subs.len(), Ordering::Release);
    }
}

pub struct ContainerLogStore {
    shards: Box<[SpscContainerLogRing]>,
    shard_mask: usize,
    subscribers: Mutex<Vec<Arc<SubscriberInner>>>,
    pub active_subscriber_count: AtomicUsize,
    next_subscriber_id: AtomicU64,
    batch_bytes: usize,
    batch_pool: OnceLock<Arc<ContainerLogBatchPool>>,
}

impl Default for ContainerLogStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ContainerLogStore {
    pub fn new() -> Self {
        let topo = velda_core::hardware::global_hardware_topology();
        Self::with_cores_and_capacity(
            topo.cpu.available_cores,
            DEFAULT_CONTAINER_LOG_RING_BYTES,
            CONTAINER_LOG_DEFAULT_BATCH_BYTES,
        )
    }

    pub fn with_cores_and_capacity(cores: usize, ring_bytes: usize, batch_bytes: usize) -> Self {
        let active_cores = cores.clamp(1, MAX_METRIC_WORKERS).next_power_of_two();
        let shard_mask = active_cores - 1;
        let mut shards = Vec::with_capacity(active_cores);
        for _ in 0..active_cores {
            shards.push(SpscContainerLogRing::new(ring_bytes));
        }

        Self {
            shards: shards.into_boxed_slice(),
            shard_mask,
            subscribers: Mutex::new(Vec::new()),
            active_subscriber_count: AtomicUsize::new(0),
            next_subscriber_id: AtomicU64::new(1),
            batch_bytes,
            batch_pool: OnceLock::new(),
        }
    }

    #[inline]
    fn batch_pool_or_init(&self) -> &Arc<ContainerLogBatchPool> {
        self.batch_pool
            .get_or_init(|| ContainerLogBatchPool::for_cores(self.shards.len(), self.batch_bytes))
    }

    #[inline(always)]
    pub fn has_subscribers(&self) -> bool {
        self.active_subscriber_count.load(Ordering::Relaxed) > 0
    }

    #[inline(always)]
    pub fn emit(
        &self,
        ts_epoch_ms: u64,
        request_id: u128,
        payload: &[u8],
        truncated: bool,
    ) -> bool {
        self.emit_on_core(
            current_worker_lane(),
            ts_epoch_ms,
            request_id,
            payload,
            truncated,
        )
    }

    #[inline(always)]
    pub fn emit_on_core(
        &self,
        core_id: usize,
        ts_epoch_ms: u64,
        request_id: u128,
        payload: &[u8],
        truncated: bool,
    ) -> bool {
        let idx = core_id & self.shard_mask;
        // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
        unsafe {
            self.shards
                .get_unchecked(idx)
                .push(ts_epoch_ms, request_id, payload, truncated)
        }
    }

    pub fn subscribe(self: &Arc<Self>, max_batches: usize) -> ContainerLogSubscriber {
        let pool = self.batch_pool_or_init();
        let id = self.next_subscriber_id.fetch_add(1, Ordering::Relaxed);
        let pool_cap = (pool.total_slots() / 2).clamp(CONTAINER_LOG_SUBPOOL_BATCHES / 2, 256);
        let capped = max_batches.clamp(4, pool_cap);
        let trigger_batches = DEFAULT_CONTAINER_LOG_TRIGGER_THRESHOLD.min(capped);
        let inner = Arc::new(SubscriberInner {
            id,
            max_batches: capped,
            trigger_batches,
            state: Mutex::new(SubscriberQueueState {
                queue: VecDeque::with_capacity(capped),
                waker: None,
            }),
            dropped_batches: AtomicU64::new(0),
        });

        let mut subs = self.subscribers.lock().unwrap();
        subs.push(Arc::clone(&inner));
        self.active_subscriber_count
            .store(subs.len(), Ordering::Release);
        drop(subs);

        ContainerLogSubscriber {
            inner,
            store: Arc::clone(self),
        }
    }

    pub fn flush_lane(&self, lane: usize) -> usize {
        let idx = lane & self.shard_mask;
        // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
        let ring = unsafe { self.shards.get_unchecked(idx) };

        if self.active_subscriber_count.load(Ordering::Acquire) == 0 {
            return ring.discard_all();
        }

        let subs_guard = self.subscribers.lock().unwrap();
        if subs_guard.is_empty() {
            return ring.discard_all();
        }
        let subs: Vec<Arc<SubscriberInner>> = subs_guard.iter().cloned().collect();
        drop(subs_guard);

        let pool = self.batch_pool_or_init();
        let batch = if let Some(token) = pool.acquire_slot_for_lane(idx) {
            let slot = pool.slot(token.subpool_idx, token.slot_bit);
            // SAFETY: `token` grants exclusive write ownership of `slot` until leases are published.
            let dst =
                unsafe { std::slice::from_raw_parts_mut(slot.bytes_ptr, slot.bytes_cap as usize) };
            let (written, entries) = ring.drain_into_slice(dst);
            if written == 0 {
                pool.release_slot(token.subpool_idx, token.slot_bit);
                return 0;
            }
            // SAFETY: `token` grants exclusive write ownership prior to publishing leases.
            let slice = unsafe {
                slot.set_written(written, entries);
                slot.bytes_slice()
            };
            slot.leases.store(1, Ordering::Release);
            ContainerLogBatch::from_pooled(token, slice, entries, Arc::clone(pool))
        } else {
            let (bytes, entries) = ring.drain_into_vec(self.batch_bytes);
            if bytes.is_empty() {
                return 0;
            }
            ContainerLogBatch::from_arc(Arc::from(bytes), entries)
        };

        let drained_bytes = batch.len();
        let active_count = subs.len();
        let mut batch_opt = Some(batch);

        for (i, sub) in subs.iter().enumerate() {
            let item = if i + 1 == active_count {
                batch_opt.take().unwrap()
            } else {
                batch_opt.as_ref().unwrap().clone()
            };
            let wake = {
                let mut state = sub.state.lock().unwrap();
                if state.queue.len() >= sub.max_batches {
                    state.queue.pop_front();
                    sub.dropped_batches.fetch_add(1, Ordering::Relaxed);
                }
                state.queue.push_back(item);
                if state.queue.len() >= sub.trigger_batches {
                    state.waker.take()
                } else {
                    None
                }
            };
            if let Some(w) = wake {
                w.wake();
            }
        }

        drained_bytes
    }

    pub fn flush_lane_budget(&self, lane: usize, max_batches: usize) -> usize {
        if self.active_subscriber_count.load(Ordering::Acquire) == 0 {
            let idx = lane & self.shard_mask;
            // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
            let ring = unsafe { self.shards.get_unchecked(idx) };
            return ring.discard_all();
        }
        let mut total = 0usize;
        for _ in 0..max_batches.max(1) {
            let drained = self.flush_lane(lane);
            if drained == 0 {
                break;
            }
            total += drained;
        }
        total
    }

    pub fn flush_all_lanes(&self) -> usize {
        let mut total = 0usize;
        for lane in 0..self.shards.len() {
            total += self.flush_lane(lane);
        }
        total
    }

    pub fn written_bytes_total(&self) -> u64 {
        self.shards.iter().map(|s| s.written_bytes()).sum()
    }

    pub fn ring_dropped_entries_total(&self) -> u64 {
        self.shards.iter().map(|s| s.dropped_entries()).sum()
    }

    pub fn ring_dropped_bytes_total(&self) -> u64 {
        self.shards.iter().map(|s| s.dropped_bytes()).sum()
    }
}

static GLOBAL_CONTAINER_LOG_STORE: OnceLock<Arc<ContainerLogStore>> = OnceLock::new();

#[cold]
#[inline(never)]
fn init_default_container_log_store() -> &'static Arc<ContainerLogStore> {
    GLOBAL_CONTAINER_LOG_STORE.get_or_init(|| Arc::new(ContainerLogStore::new()))
}

#[inline(always)]
pub fn global_container_log_store() -> &'static Arc<ContainerLogStore> {
    match GLOBAL_CONTAINER_LOG_STORE.get() {
        Some(store) => store,
        None => init_default_container_log_store(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::container_log::format::format_container_log_batch_iso8601;

    #[test]
    fn byte_ring_fanout_and_format() {
        let store = Arc::new(ContainerLogStore::with_cores_and_capacity(
            2,
            16 * 1024,
            4096,
        ));
        let sub1 = store.subscribe(8);
        let sub2 = store.subscribe(8);
        assert!(store.has_subscribers());

        assert!(store.emit_on_core(
            0,
            1_735_689_599_123,
            0x0000_0000_0000_0000_1122_3344_5566_7788,
            b"hello\nworld\n",
            false
        ));
        assert!(store.emit_on_core(
            0,
            1_735_689_599_456,
            0x0000_0000_0000_0000_99aa_bbcc_ddee_ff00,
            b"boom",
            true
        ));

        let drained = store.flush_lane(0);
        assert!(drained > 0);

        let b1 = sub1.try_recv_batch().expect("sub1 batch");
        let b2 = sub2.try_recv_batch().expect("sub2 batch");
        assert_eq!(b1.entry_count(), 2);
        assert_eq!(b1.as_bytes(), b2.as_bytes());

        let mut text = Vec::new();
        let lines = format_container_log_batch_iso8601(b1.as_bytes(), &mut text);
        assert_eq!(lines, 3);
        let rendered = std::str::from_utf8(&text).unwrap();
        assert_eq!(
            rendered,
            "2024-12-31T23:59:59.123Z 00000000000000001122334455667788 hello\n\
2024-12-31T23:59:59.123Z 00000000000000001122334455667788 world\n\
2024-12-31T23:59:59.456Z 000000000000000099aabbccddeeff00 boom\n"
        );
    }
}
