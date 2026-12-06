use std::cell::UnsafeCell;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use velda_core::lut::InternalStatus;
use velda_core::memory::{
    ContiguousRegion, PAGE_SIZE, alloc_contiguous_or_dedicated, register_global_owner,
};

use super::record::{BATCH_FLAG_HAS_ERRORS, TelemetryBatchSummary, TelemetryRecord};

pub const DEFAULT_CORE_RING_CAPACITY: usize = 8192;

#[repr(C, align(64))]
struct RingGeometry {
    capacity: usize,
    mask: usize,
    base: NonNull<UnsafeCell<TelemetryRecord>>,
}

#[repr(C, align(64))]
struct ProducerLine {
    head: AtomicUsize,
    cached_tail: AtomicUsize,
    dropped: AtomicU64,
}

#[repr(C, align(64))]
struct ConsumerLine {
    tail: AtomicUsize,
    cached_head: AtomicUsize,
}

#[repr(C, align(64))]
struct ArenaSlot(ContiguousRegion);

#[repr(C, align(64))]
pub(crate) struct SpscTelemetryRing {
    geo: RingGeometry,
    producer: ProducerLine,
    consumer: ConsumerLine,
    arena: ArenaSlot,
}

const _: () = assert!(std::mem::size_of::<SpscTelemetryRing>() == 256);
const _: () = assert!(std::mem::align_of::<SpscTelemetryRing>() == 64);

// SAFETY: Single-producer / single-consumer slot ownership is synchronized via Release/Acquire
// on `producer.head` and `consumer.tail`, and `arena` backs `geo.base` for the struct's lifetime.
unsafe impl Send for SpscTelemetryRing {}
// SAFETY: Producer and consumer touch disjoint ring indices synchronized by `head`/`tail` atomics.
unsafe impl Sync for SpscTelemetryRing {}

impl SpscTelemetryRing {
    pub(crate) fn new(capacity: usize) -> Self {
        let cap = capacity.max(64).next_power_of_two();
        let mask = cap - 1;
        let total_bytes = cap * std::mem::size_of::<TelemetryRecord>();
        let num_pages = total_bytes.div_ceil(PAGE_SIZE);
        let owner = register_global_owner("telemetry_ring");
        let mut region = alloc_contiguous_or_dedicated(owner, num_pages);
        region.as_mut_slice()[..total_bytes].fill(0);
        let base_ptr = region.as_mut_ptr() as *mut UnsafeCell<TelemetryRecord>;
        debug_assert!((base_ptr as usize) & 63 == 0);
        let base = NonNull::new(base_ptr).expect("ring ContiguousRegion returned null");

        Self {
            geo: RingGeometry {
                capacity: cap,
                mask,
                base,
            },
            producer: ProducerLine {
                head: AtomicUsize::new(0),
                cached_tail: AtomicUsize::new(0),
                dropped: AtomicU64::new(0),
            },
            consumer: ConsumerLine {
                tail: AtomicUsize::new(0),
                cached_head: AtomicUsize::new(0),
            },
            arena: ArenaSlot(region),
        }
    }

    #[cold]
    #[inline(never)]
    fn check_full_or_drop(&self, head: usize) -> bool {
        let tail = self.consumer.tail.load(Ordering::Acquire);
        self.producer.cached_tail.store(tail, Ordering::Relaxed);
        if head.wrapping_sub(tail) >= self.geo.capacity {
            self.producer.dropped.fetch_add(1, Ordering::Relaxed);
            return true;
        }
        false
    }

    #[inline(always)]
    pub(crate) fn push(&self, record: &TelemetryRecord) -> bool {
        let head = self.producer.head.load(Ordering::Relaxed);
        let tail = self.producer.cached_tail.load(Ordering::Relaxed);

        if head.wrapping_sub(tail) >= self.geo.capacity && self.check_full_or_drop(head) {
            return false;
        }

        let idx = head & self.geo.mask;
        // SAFETY: `idx < self.geo.capacity`, the ring is not full so producer has exclusive write
        // access to slot `idx`, and both `record` and `dst` are 64-byte aligned 256-byte structs.
        unsafe {
            let dst = (*self.geo.base.as_ptr().add(idx)).get();
            debug_assert!((dst as usize) & 63 == 0);

            #[cfg(target_arch = "x86_64")]
            {
                use core::arch::x86_64::*;
                if cfg!(target_feature = "avx2") {
                    let s = record as *const TelemetryRecord as *const __m256i;
                    let d = dst as *mut __m256i;
                    let v0 = _mm256_load_si256(s);
                    let v1 = _mm256_load_si256(s.add(1));
                    let v2 = _mm256_load_si256(s.add(2));
                    let v3 = _mm256_load_si256(s.add(3));
                    let v4 = _mm256_load_si256(s.add(4));
                    let v5 = _mm256_load_si256(s.add(5));
                    let v6 = _mm256_load_si256(s.add(6));
                    let v7 = _mm256_load_si256(s.add(7));
                    _mm256_stream_si256(d, v0);
                    _mm256_stream_si256(d.add(1), v1);
                    _mm256_stream_si256(d.add(2), v2);
                    _mm256_stream_si256(d.add(3), v3);
                    _mm256_stream_si256(d.add(4), v4);
                    _mm256_stream_si256(d.add(5), v5);
                    _mm256_stream_si256(d.add(6), v6);
                    _mm256_stream_si256(d.add(7), v7);
                    _mm_sfence();
                } else {
                    let s = record as *const TelemetryRecord as *const __m128i;
                    let d = dst as *mut __m128i;
                    for i in 0..16 {
                        let v = _mm_load_si128(s.add(i));
                        _mm_stream_si128(d.add(i), v);
                    }
                    _mm_sfence();
                }
            }

            #[cfg(not(target_arch = "x86_64"))]
            {
                std::ptr::copy_nonoverlapping(record as *const TelemetryRecord, dst, 1);
                std::sync::atomic::fence(Ordering::Release);
            }
        }

        self.producer
            .head
            .store(head.wrapping_add(1), Ordering::Release);
        true
    }

    #[inline]
    pub(crate) fn discard_all(&self) -> usize {
        let tail = self.consumer.tail.load(Ordering::Relaxed);
        let head = self.producer.head.load(Ordering::Acquire);
        let count = head.wrapping_sub(tail);
        if count > 0 {
            self.consumer.cached_head.store(head, Ordering::Relaxed);
            self.consumer.tail.store(head, Ordering::Release);
        }
        count
    }

    pub(crate) fn drain_batch_into_with_summary(
        &self,
        target: &mut Vec<TelemetryRecord>,
        max_records: usize,
    ) -> (usize, TelemetryBatchSummary) {
        let tail = self.consumer.tail.load(Ordering::Relaxed);
        let mut head = self.consumer.cached_head.load(Ordering::Relaxed);

        let mut avail = head.wrapping_sub(tail);
        if avail == 0 {
            head = self.producer.head.load(Ordering::Acquire);
            self.consumer.cached_head.store(head, Ordering::Relaxed);
            avail = head.wrapping_sub(tail);
            if avail == 0 {
                return (0, TelemetryBatchSummary::default());
            }
        }

        let to_take = avail.min(max_records).min(target.capacity());
        target.clear();
        let spare = target.spare_capacity_mut();

        let mask = self.geo.mask;
        let base = self.geo.base.as_ptr();

        let mut first_ts_ns: u64 = 0;
        let mut last_ts_ns: u64 = 0;
        let mut error_count: u32 = 0;
        let mut payload_bytes: u32 = 0;
        let mut url_bytes_sum: u32 = 0;

        for (i, slot_uninit) in spare[..to_take].iter_mut().enumerate() {
            let idx = tail.wrapping_add(i) & mask;

            #[cfg(target_arch = "x86_64")]
            if i + 4 < to_take {
                let prefetch_idx = tail.wrapping_add(i + 4) & mask;
                // SAFETY: `prefetch_idx < capacity` and `_mm_prefetch` is a non-faulting hint.
                unsafe {
                    use core::arch::x86_64::*;
                    let slot = (*base.add(prefetch_idx)).get() as *const i8;
                    _mm_prefetch(slot, _MM_HINT_T1);
                    _mm_prefetch(slot.add(64), _MM_HINT_T1);
                    _mm_prefetch(slot.add(128), _MM_HINT_T1);
                    _mm_prefetch(slot.add(192), _MM_HINT_T1);
                }
            }

            // SAFETY: `idx < capacity` and `head` Acquire load published slot `idx` for consumer read.
            let src = unsafe { (*base.add(idx)).get() };
            let dst = slot_uninit.as_mut_ptr();

            debug_assert!((src as usize) & 63 == 0);
            debug_assert!((dst as usize) & 63 == 0);

            #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
            // SAFETY: `src` and `dst` are 64-byte aligned, non-overlapping 256-byte `TelemetryRecord`
            // slots; AVX2 is enabled at compile time and `src` was initialized by the producer.
            let (ts_ns, rx_tx, url_len, status_raw) = unsafe {
                use core::arch::x86_64::*;
                let s = src as *const __m256i;
                let d = dst as *mut __m256i;

                let v0 = _mm256_stream_load_si256(s);
                let v1 = _mm256_stream_load_si256(s.add(1));
                let v2 = _mm256_stream_load_si256(s.add(2));
                let v3 = _mm256_stream_load_si256(s.add(3));
                let v4 = _mm256_stream_load_si256(s.add(4));
                let v5 = _mm256_stream_load_si256(s.add(5));
                let v6 = _mm256_stream_load_si256(s.add(6));
                let v7 = _mm256_stream_load_si256(s.add(7));

                let ts_ns = _mm256_extract_epi64::<0>(v1) as u64;
                let io_w = _mm256_extract_epi64::<1>(v1) as u64;
                let rx = (io_w & 0xFFFF_FFFF) as u32;
                let tx = (io_w >> 32) as u32;
                let tail_w = _mm256_extract_epi64::<3>(v1) as u64;
                let status_raw = ((tail_w >> 48) & 0xFF) as u8;
                let cl1_w0 = _mm256_extract_epi64::<0>(v2) as u64;
                let url_len = ((cl1_w0 >> 48) & 0xFFFF) as u32;

                _mm256_stream_si256(d, v0);
                _mm256_stream_si256(d.add(1), v1);
                _mm256_stream_si256(d.add(2), v2);
                _mm256_stream_si256(d.add(3), v3);
                _mm256_stream_si256(d.add(4), v4);
                _mm256_stream_si256(d.add(5), v5);
                _mm256_stream_si256(d.add(6), v6);
                _mm256_stream_si256(d.add(7), v7);

                (ts_ns, rx.saturating_add(tx), url_len, status_raw)
            };

            #[cfg(all(target_arch = "x86_64", not(target_feature = "avx2")))]
            // SAFETY: `src` and `dst` are 64-byte aligned, non-overlapping 256-byte `TelemetryRecord`
            // slots; SSE2 is baseline on x86_64 and `src` was initialized by the producer.
            let (ts_ns, rx_tx, url_len, status_raw) = unsafe {
                use core::arch::x86_64::*;
                let rec = &*src;
                let summary_tuple = (
                    rec.ingress_time_nanos,
                    rec.bytes_rx.saturating_add(rec.bytes_tx),
                    rec.url_len as u32,
                    rec.internal_status as u8,
                );
                let s = src as *const __m128i;
                let d = dst as *mut __m128i;
                for k in 0..16 {
                    let v = _mm_load_si128(s.add(k));
                    _mm_stream_si128(d.add(k), v);
                }
                summary_tuple
            };

            #[cfg(not(target_arch = "x86_64"))]
            // SAFETY: `src` is an initialized ring slot and `dst` is a disjoint writable slot.
            let (ts_ns, rx_tx, url_len, status_raw) = unsafe {
                let rec = &*src;
                let summary_tuple = (
                    rec.ingress_time_nanos,
                    rec.bytes_rx.saturating_add(rec.bytes_tx),
                    rec.url_len as u32,
                    rec.internal_status as u8,
                );
                std::ptr::copy_nonoverlapping(src, dst, 1);
                summary_tuple
            };

            if i == 0 {
                first_ts_ns = ts_ns;
            }
            last_ts_ns = ts_ns;
            if status_raw != InternalStatus::Completed as u8 {
                error_count += 1;
            }
            payload_bytes = payload_bytes.saturating_add(rx_tx);
            url_bytes_sum = url_bytes_sum.saturating_add(url_len.min(184));
        }

        #[cfg(target_arch = "x86_64")]
        // SAFETY: SSE2 `_mm_sfence` orders the non-temporal streaming stores before exposing `target`.
        unsafe {
            use core::arch::x86_64::_mm_sfence;
            _mm_sfence();
        }

        // SAFETY: All `to_take` elements in `target` were initialized above via direct SIMD/pointer copy.
        unsafe {
            target.set_len(to_take);
        }

        self.consumer
            .tail
            .store(tail.wrapping_add(to_take), Ordering::Release);

        let flags = if error_count > 0 {
            BATCH_FLAG_HAS_ERRORS
        } else {
            0
        };
        let summary = TelemetryBatchSummary {
            first_ts_ns,
            last_ts_ns,
            error_count,
            payload_bytes,
            url_bytes_sum,
            flags,
        };
        (to_take, summary)
    }

    pub(crate) fn drain_batch_with_summary(
        &self,
        max_records: usize,
    ) -> (Vec<TelemetryRecord>, TelemetryBatchSummary) {
        let mut out = Vec::with_capacity(max_records.min(4096));
        let (_, summary) = self.drain_batch_into_with_summary(&mut out, max_records);
        (out, summary)
    }

    #[inline]
    pub(crate) fn emitted_count(&self) -> u64 {
        self.producer.head.load(Ordering::Relaxed) as u64
    }

    #[inline]
    pub(crate) fn dropped_count(&self) -> u64 {
        self.producer.dropped.load(Ordering::Relaxed)
    }
}
