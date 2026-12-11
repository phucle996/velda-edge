use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use velda_core::memory::{
    ArenaRegion, FLAG_LOCAL, PAGE_SIZE, acquire_or_dedicated, register_global_owner,
};

use super::format::{
    CONTAINER_LOG_HEADER_BYTES, CONTAINER_LOG_MAX_PAYLOAD_BYTES, ContainerLogFrameHeader,
};

pub const DEFAULT_CONTAINER_LOG_RING_BYTES: usize = 256 * 1024;
const MIN_CONTAINER_LOG_RING_BYTES: usize = 16 * 1024;

#[repr(C, align(64))]
struct RingGeometry {
    capacity: usize,
    mask: usize,
    base: NonNull<u8>,
}

#[repr(C, align(64))]
struct ProducerLine {
    head: AtomicUsize,
    cached_tail: AtomicUsize,
    dropped_entries: AtomicU64,
    dropped_bytes: AtomicU64,
}

#[repr(C, align(64))]
struct ConsumerLine {
    tail: AtomicUsize,
    cached_head: AtomicUsize,
}

#[repr(C, align(64))]
struct ArenaSlot(ArenaRegion);

#[repr(C, align(64))]
pub(crate) struct SpscContainerLogRing {
    geo: RingGeometry,
    producer: ProducerLine,
    consumer: ConsumerLine,
    arena: ArenaSlot,
}

const _: () = assert!(std::mem::size_of::<SpscContainerLogRing>() == 256);
const _: () = assert!(std::mem::align_of::<SpscContainerLogRing>() == 64);

// SAFETY: Single-producer / single-consumer byte-range ownership is synchronized via Release/Acquire
// on `producer.head` and `consumer.tail`, and `arena` backs `geo.base` for the struct's lifetime.
unsafe impl Send for SpscContainerLogRing {}
// SAFETY: Producer and consumer operate on disjoint byte ranges synchronized by `head`/`tail`.
unsafe impl Sync for SpscContainerLogRing {}

impl SpscContainerLogRing {
    pub(crate) fn new(capacity_bytes: usize) -> Self {
        let cap = capacity_bytes
            .max(MIN_CONTAINER_LOG_RING_BYTES)
            .next_power_of_two();
        let mask = cap - 1;
        let num_pages = cap.div_ceil(PAGE_SIZE);
        let owner = register_global_owner("container_log_ring");
        let mut region = acquire_or_dedicated(owner, num_pages, FLAG_LOCAL);
        region.as_mut_slice()[..cap].fill(0);
        let base = NonNull::new(region.as_mut_ptr()).expect("container log ring ArenaRegion null");

        Self {
            geo: RingGeometry {
                capacity: cap,
                mask,
                base,
            },
            producer: ProducerLine {
                head: AtomicUsize::new(0),
                cached_tail: AtomicUsize::new(0),
                dropped_entries: AtomicU64::new(0),
                dropped_bytes: AtomicU64::new(0),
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
    fn refresh_tail_or_drop(&self, head: usize, needed: usize) -> bool {
        let tail = self.consumer.tail.load(Ordering::Acquire);
        self.producer.cached_tail.store(tail, Ordering::Relaxed);
        let free = self.geo.capacity - head.wrapping_sub(tail);
        if free < needed {
            self.producer
                .dropped_entries
                .fetch_add(1, Ordering::Relaxed);
            self.producer
                .dropped_bytes
                .fetch_add(needed as u64, Ordering::Relaxed);
            return false;
        }
        true
    }

    #[inline(always)]
    fn write_wrapped(&self, start: usize, src: &[u8]) {
        let off = start & self.geo.mask;
        let first = (self.geo.capacity - off).min(src.len());
        // SAFETY: Producer exclusively owns `[start..start+src.len())` within `geo.capacity`.
        unsafe {
            let base = self.geo.base.as_ptr();
            std::ptr::copy_nonoverlapping(src.as_ptr(), base.add(off), first);
            if first < src.len() {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(first), base, src.len() - first);
            }
        }
    }

    #[inline(always)]
    fn read_wrapped(&self, start: usize, dst: &mut [u8]) {
        let off = start & self.geo.mask;
        let first = (self.geo.capacity - off).min(dst.len());
        // SAFETY: Consumer exclusively owns `[start..start+dst.len())` published before `head`.
        unsafe {
            let base = self.geo.base.as_ptr();
            std::ptr::copy_nonoverlapping(base.add(off), dst.as_mut_ptr(), first);
            if first < dst.len() {
                std::ptr::copy_nonoverlapping(base, dst.as_mut_ptr().add(first), dst.len() - first);
            }
        }
    }

    #[inline(always)]
    pub(crate) fn push(
        &self,
        ts_epoch_ms: u64,
        request_id: u128,
        payload: &[u8],
        truncated: bool,
    ) -> bool {
        if payload.is_empty() {
            return true;
        }
        let clipped_len = payload.len().min(CONTAINER_LOG_MAX_PAYLOAD_BYTES);
        let was_clipped = truncated || clipped_len < payload.len();
        let frame_bytes = CONTAINER_LOG_HEADER_BYTES + clipped_len;
        if frame_bytes > self.geo.capacity {
            self.producer
                .dropped_entries
                .fetch_add(1, Ordering::Relaxed);
            self.producer
                .dropped_bytes
                .fetch_add(frame_bytes as u64, Ordering::Relaxed);
            return false;
        }

        let head = self.producer.head.load(Ordering::Relaxed);
        let cached_tail = self.producer.cached_tail.load(Ordering::Relaxed);
        let free = self.geo.capacity - head.wrapping_sub(cached_tail);
        if free < frame_bytes && !self.refresh_tail_or_drop(head, frame_bytes) {
            return false;
        }

        let hdr = ContainerLogFrameHeader {
            ts_epoch_ms,
            request_id,
            payload_len: clipped_len as u32,
            truncated: was_clipped,
        }
        .encode();

        self.write_wrapped(head, &hdr);
        self.write_wrapped(
            head.wrapping_add(CONTAINER_LOG_HEADER_BYTES),
            &payload[..clipped_len],
        );
        self.producer
            .head
            .store(head.wrapping_add(frame_bytes), Ordering::Release);
        true
    }

    pub(crate) fn drain_into_slice(&self, dst: &mut [u8]) -> (usize, u32) {
        if dst.len() < CONTAINER_LOG_HEADER_BYTES {
            return (0, 0);
        }
        let tail = self.consumer.tail.load(Ordering::Relaxed);
        let mut head = self.consumer.cached_head.load(Ordering::Relaxed);
        let mut avail = head.wrapping_sub(tail);
        if avail < CONTAINER_LOG_HEADER_BYTES {
            head = self.producer.head.load(Ordering::Acquire);
            self.consumer.cached_head.store(head, Ordering::Relaxed);
            avail = head.wrapping_sub(tail);
            if avail < CONTAINER_LOG_HEADER_BYTES {
                return (0, 0);
            }
        }

        let mut read_pos = tail;
        let mut out_len = 0usize;
        let mut entries = 0u32;

        while head.wrapping_sub(read_pos) >= CONTAINER_LOG_HEADER_BYTES {
            let mut hdr_raw = [0u8; CONTAINER_LOG_HEADER_BYTES];
            self.read_wrapped(read_pos, &mut hdr_raw);
            let hdr = ContainerLogFrameHeader::decode(&hdr_raw);
            let frame_len = CONTAINER_LOG_HEADER_BYTES + hdr.payload_len as usize;
            if frame_len > head.wrapping_sub(read_pos) {
                break;
            }
            if out_len + frame_len > dst.len() {
                if entries == 0 {
                    read_pos = read_pos.wrapping_add(frame_len);
                    continue;
                }
                break;
            }
            dst[out_len..out_len + CONTAINER_LOG_HEADER_BYTES].copy_from_slice(&hdr_raw);
            self.read_wrapped(
                read_pos.wrapping_add(CONTAINER_LOG_HEADER_BYTES),
                &mut dst[out_len + CONTAINER_LOG_HEADER_BYTES..out_len + frame_len],
            );
            out_len += frame_len;
            read_pos = read_pos.wrapping_add(frame_len);
            entries += 1;
        }

        if read_pos != tail {
            self.consumer.tail.store(read_pos, Ordering::Release);
        }
        (out_len, entries)
    }

    pub(crate) fn drain_into_vec(&self, max_bytes: usize) -> (Vec<u8>, u32) {
        let cap = max_bytes.clamp(CONTAINER_LOG_HEADER_BYTES, self.geo.capacity);
        let mut buf = vec![0u8; cap];
        let (written, entries) = self.drain_into_slice(&mut buf);
        buf.truncate(written);
        (buf, entries)
    }

    pub(crate) fn discard_all(&self) -> usize {
        let tail = self.consumer.tail.load(Ordering::Relaxed);
        let head = self.producer.head.load(Ordering::Acquire);
        self.consumer.cached_head.store(head, Ordering::Relaxed);
        let avail = head.wrapping_sub(tail);
        if avail > 0 {
            self.consumer.tail.store(head, Ordering::Release);
        }
        avail
    }

    #[inline(always)]
    pub(crate) fn written_bytes(&self) -> u64 {
        self.producer.head.load(Ordering::Relaxed) as u64
    }

    #[inline(always)]
    pub(crate) fn dropped_entries(&self) -> u64 {
        self.producer.dropped_entries.load(Ordering::Relaxed)
    }

    #[inline(always)]
    pub(crate) fn dropped_bytes(&self) -> u64 {
        self.producer.dropped_bytes.load(Ordering::Relaxed)
    }
}
