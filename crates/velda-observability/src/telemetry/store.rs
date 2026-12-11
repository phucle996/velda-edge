use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll, Waker};

use crate::metrics::{MAX_METRIC_WORKERS, current_worker_lane};

use super::pool::{SUBPOOL_BATCHES, TelemetryBatch, TelemetryBatchPool};
use super::record::TelemetryRecord;
use super::ring::{DEFAULT_CORE_RING_CAPACITY, SpscTelemetryRing};

pub const DEFAULT_BATCH_TRIGGER_THRESHOLD: usize = 32;

struct SubscriberQueueState {
    queue: VecDeque<TelemetryBatch>,
    waker: Option<Waker>,
}

struct SubscriberInner {
    id: u64,
    is_trace: bool,
    max_batches: usize,
    trigger_batches: usize,
    state: Mutex<SubscriberQueueState>,
    dropped_batches: AtomicU64,
}

pub struct BatchThresholdFuture<'a> {
    inner: &'a SubscriberInner,
    threshold: usize,
}

impl Future for BatchThresholdFuture<'_> {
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

pub struct TelemetrySubscriber {
    inner: Arc<SubscriberInner>,
    store: Arc<TelemetryStore>,
}

impl TelemetrySubscriber {
    pub fn try_recv_batch(&self) -> Option<TelemetryBatch> {
        self.inner.state.lock().unwrap().queue.pop_front()
    }

    pub fn drain_batches(&self, max_batches: usize) -> Vec<TelemetryBatch> {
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
    pub fn queued_batches(&self) -> usize {
        self.inner.state.lock().unwrap().queue.len()
    }

    #[inline]
    pub fn trigger_threshold(&self) -> usize {
        self.inner.trigger_batches
    }

    #[inline]
    pub fn wait_for_batch_threshold(&self) -> BatchThresholdFuture<'_> {
        BatchThresholdFuture {
            inner: &self.inner,
            threshold: self.inner.trigger_batches,
        }
    }

    #[inline]
    pub fn wait_for_batches(&self, threshold: usize) -> BatchThresholdFuture<'_> {
        BatchThresholdFuture {
            inner: &self.inner,
            threshold: threshold.clamp(1, self.inner.max_batches),
        }
    }

    #[inline]
    pub fn dropped_batches(&self) -> u64 {
        self.inner.dropped_batches.load(Ordering::Relaxed)
    }
}

impl Drop for TelemetrySubscriber {
    fn drop(&mut self) {
        let mut subs = self.store.subscribers.lock().unwrap();
        subs.retain(|s| s.id != self.inner.id);
        self.store
            .active_subscriber_count
            .store(subs.len(), Ordering::Release);
        if self.inner.is_trace {
            let traces = subs.iter().filter(|s| s.is_trace).count();
            self.store
                .active_trace_subscriber_count
                .store(traces, Ordering::Release);
        }
    }
}

pub struct TelemetryStore {
    shards: Box<[SpscTelemetryRing]>,
    shard_mask: usize,
    subscribers: Mutex<Vec<Arc<SubscriberInner>>>,
    pub active_subscriber_count: AtomicUsize,
    pub active_trace_subscriber_count: AtomicUsize,
    next_subscriber_id: AtomicU64,
    pool_memory_bytes: usize,
    batch_pool: OnceLock<Arc<TelemetryBatchPool>>,
}

impl Default for TelemetryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryStore {
    pub fn new() -> Self {
        let topo = velda_core::hardware::global_hardware_topology();
        Self::with_hardware(
            topo.cpu.available_cores,
            DEFAULT_CORE_RING_CAPACITY,
            topo.memory.total_bytes,
        )
    }

    pub fn with_cores_and_capacity(cores: usize, ring_capacity: usize) -> Self {
        Self::with_hardware(cores, ring_capacity, 0)
    }

    pub fn with_hardware(cores: usize, ring_capacity: usize, memory_bytes: usize) -> Self {
        let active_cores = cores.clamp(1, MAX_METRIC_WORKERS).next_power_of_two();
        let shard_mask = active_cores - 1;
        let mut shards = Vec::with_capacity(active_cores);
        for _ in 0..active_cores {
            shards.push(SpscTelemetryRing::new(ring_capacity));
        }

        Self {
            shards: shards.into_boxed_slice(),
            shard_mask,
            subscribers: Mutex::new(Vec::new()),
            active_subscriber_count: AtomicUsize::new(0),
            active_trace_subscriber_count: AtomicUsize::new(0),
            next_subscriber_id: AtomicU64::new(1),
            pool_memory_bytes: memory_bytes,
            batch_pool: OnceLock::new(),
        }
    }

    #[inline]
    pub fn batch_pool(&self) -> Option<&Arc<TelemetryBatchPool>> {
        self.batch_pool.get()
    }

    #[inline]
    fn batch_pool_or_init(&self) -> &Arc<TelemetryBatchPool> {
        self.batch_pool.get_or_init(|| {
            TelemetryBatchPool::for_hardware(self.shards.len(), self.pool_memory_bytes)
        })
    }

    #[inline(always)]
    pub fn emit(&self, record: &TelemetryRecord) -> bool {
        self.emit_on_core(current_worker_lane(), record)
    }

    #[inline(always)]
    pub fn emit_on_core(&self, core_id: usize, record: &TelemetryRecord) -> bool {
        let idx = core_id & self.shard_mask;
        // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
        unsafe { self.shards.get_unchecked(idx).push(record) }
    }

    #[cold]
    #[inline(never)]
    pub fn emit_cold(&self, record: &TelemetryRecord) -> bool {
        let idx = current_worker_lane() & self.shard_mask;
        // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
        unsafe { self.shards.get_unchecked(idx).push(record) }
    }

    #[inline(always)]
    pub fn has_trace_subscribers(&self) -> bool {
        self.active_trace_subscriber_count.load(Ordering::Relaxed) > 0
    }

    pub fn subscribe(self: &Arc<Self>, max_batches: usize) -> TelemetrySubscriber {
        self.subscribe_with_kind(max_batches, false)
    }

    pub fn subscribe_traces(self: &Arc<Self>, max_batches: usize) -> TelemetrySubscriber {
        self.subscribe_with_kind(max_batches, true)
    }

    fn subscribe_with_kind(
        self: &Arc<Self>,
        max_batches: usize,
        is_trace: bool,
    ) -> TelemetrySubscriber {
        let pool = self.batch_pool_or_init();
        let id = self.next_subscriber_id.fetch_add(1, Ordering::Relaxed);
        let pool_cap = (pool.total_slots() / 2).clamp(SUBPOOL_BATCHES / 2, 512);
        let capped = max_batches.clamp(4, pool_cap);
        let trigger_batches = DEFAULT_BATCH_TRIGGER_THRESHOLD.min(capped);
        let inner = Arc::new(SubscriberInner {
            id,
            is_trace,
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
        if is_trace {
            let traces = subs.iter().filter(|s| s.is_trace).count();
            self.active_trace_subscriber_count
                .store(traces, Ordering::Release);
        }
        drop(subs);

        TelemetrySubscriber {
            inner,
            store: Arc::clone(self),
        }
    }

    pub fn flush_lane(&self, lane: usize, max_batch_size: usize) -> usize {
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
            // SAFETY: `token` grants exclusive ownership of `slot` until leases are published.
            let dst = unsafe {
                std::slice::from_raw_parts_mut(
                    slot.records_ptr
                        .cast::<std::mem::MaybeUninit<TelemetryRecord>>(),
                    slot.records_cap as usize,
                )
            };
            let (count, summary) = ring.drain_batch_into_slice_with_summary(dst, max_batch_size);
            if count == 0 {
                pool.release_slot(token.subpool_idx, token.slot_bit);
                return 0;
            }
            // SAFETY: `token` grants exclusive write access to `slot` prior to publishing leases.
            let slice = unsafe {
                slot.set_len(count);
                slot.write_summary(summary);
                slot.records_slice()
            };
            slot.leases.store(1, Ordering::Release);
            TelemetryBatch::from_pooled(token, slice, Arc::clone(pool))
        } else {
            let (records, summary) = ring.drain_batch_with_summary(max_batch_size.max(64));
            if records.is_empty() {
                return 0;
            }
            TelemetryBatch::from_arc_with_summary(Arc::from(records), summary)
        };

        let count = batch.len();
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

        count
    }

    pub fn flush_lane_budget(
        &self,
        lane: usize,
        max_batch_size: usize,
        max_batches: usize,
    ) -> usize {
        if self.active_subscriber_count.load(Ordering::Acquire) == 0 {
            let idx = lane & self.shard_mask;
            // SAFETY: `shards.len()` is a power of two and `shard_mask == shards.len() - 1`.
            let ring = unsafe { self.shards.get_unchecked(idx) };
            return ring.discard_all();
        }

        let mut total = 0;
        let batch_target = max_batch_size.min(self.batch_pool_or_init().batch_capacity);
        for _ in 0..max_batches.max(1) {
            let drained = self.flush_lane(lane, max_batch_size);
            if drained == 0 {
                break;
            }
            total += drained;
            if drained < batch_target {
                break;
            }
        }
        total
    }

    pub fn flush_all_lanes(&self, max_batch_per_lane: usize) -> usize {
        let mut total = 0;
        for lane in 0..self.shards.len() {
            total += self.flush_lane(lane, max_batch_per_lane);
        }
        total
    }

    pub fn emitted_total(&self) -> u64 {
        self.shards.iter().map(|s| s.emitted_count()).sum()
    }

    pub fn ring_dropped_total(&self) -> u64 {
        self.shards.iter().map(|s| s.dropped_count()).sum()
    }
}

static GLOBAL_TELEMETRY_STORE: OnceLock<Arc<TelemetryStore>> = OnceLock::new();

#[cold]
#[inline(never)]
fn init_default_telemetry_store() -> &'static Arc<TelemetryStore> {
    GLOBAL_TELEMETRY_STORE.get_or_init(|| Arc::new(TelemetryStore::new()))
}

#[inline(always)]
pub fn global_telemetry_store() -> &'static Arc<TelemetryStore> {
    match GLOBAL_TELEMETRY_STORE.get() {
        Some(store) => store,
        None => init_default_telemetry_store(),
    }
}

pub fn init_global_telemetry_store(store: Arc<TelemetryStore>) -> Result<(), Arc<TelemetryStore>> {
    GLOBAL_TELEMETRY_STORE.set(store)
}
