use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU64, Ordering};

use crate::post_response::openai_token_quota::scanner::TokenUsage;

const PAGE_SIZE: usize = 4096;
const MAX_PROBE: usize = 8;
pub(crate) const MAX_CONSUMER_KEY_LEN: usize = 62;

pub(crate) const FLAG_EXHAUSTED: u8 = 1 << 0;
pub(crate) const FLAG_NEEDS_REFILL: u8 = 1 << 1;

#[derive(Clone, Copy)]
pub(crate) struct Fnv1aHasher {
    state: u64,
}

impl Fnv1aHasher {
    #[inline(always)]
    pub(crate) const fn new() -> Self {
        Self {
            state: 0xcbf2_9ce4_8422_2325,
        }
    }

    #[inline(always)]
    pub(crate) fn write_byte(&mut self, b: u8) {
        self.state ^= b as u64;
        self.state = self.state.wrapping_mul(0x0100_0000_01b3);
    }

    #[inline(always)]
    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_byte(b);
        }
    }

    #[inline(always)]
    pub(crate) const fn finish_non_zero(self) -> u64 {
        if self.state == 0 { 1 } else { self.state }
    }
}

impl Default for Fnv1aHasher {
    #[inline(always)]
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = Fnv1aHasher::new();
    h.write_bytes(bytes);
    h.finish_non_zero()
}

struct ContiguousPageRegion<T> {
    ptr: NonNull<u8>,
    byte_size: usize,
    cap: usize,
    _marker: PhantomData<T>,
}

// SAFETY: `ContiguousPageRegion<T>` owns its heap allocation exclusively; transferring ownership across threads is safe when `T: Send`.
unsafe impl<T: Send> Send for ContiguousPageRegion<T> {}
// SAFETY: Shared references only expose `&[T]`; concurrent shared access is safe when `T: Sync`.
unsafe impl<T: Sync> Sync for ContiguousPageRegion<T> {}

impl<T> ContiguousPageRegion<T> {
    fn with_min_elements(min_elems: usize) -> Self {
        assert!(size_of::<T>() > 0);
        assert!(align_of::<T>() <= PAGE_SIZE);

        let raw_bytes = min_elems
            .max(1)
            .checked_mul(size_of::<T>())
            .expect("ContiguousPageRegion byte size overflow");
        let byte_size = raw_bytes.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        let cap = byte_size / size_of::<T>();

        let layout = Layout::from_size_align(byte_size, PAGE_SIZE)
            .expect("Invalid ContiguousPageRegion layout");
        // SAFETY: `byte_size > 0` and `PAGE_SIZE` is a valid power-of-two alignment.
        let raw_ptr = unsafe { alloc_zeroed(layout) };
        let ptr = match NonNull::new(raw_ptr) {
            Some(p) => p,
            None => handle_alloc_error(layout),
        };

        Self {
            ptr,
            byte_size,
            cap,
            _marker: PhantomData,
        }
    }

    #[inline(always)]
    fn as_slice(&self) -> &[T] {
        // SAFETY: `ptr` is `PAGE_SIZE`-aligned, zero-initialized, and valid for `cap` elements of `T`.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().cast::<T>(), self.cap) }
    }
}

impl<T> Drop for ContiguousPageRegion<T> {
    fn drop(&mut self) {
        let layout = Layout::from_size_align(self.byte_size, PAGE_SIZE)
            .expect("Invalid ContiguousPageRegion layout on drop");
        // SAFETY: `ptr` was allocated with identical `layout` in `with_min_elements`.
        unsafe { dealloc(self.ptr.as_ptr(), layout) };
    }
}

#[repr(C, align(64))]
pub(crate) struct UsageSlot {
    pub(crate) consumer_hash: AtomicU64,
    pub(crate) local_remaining: AtomicI64,
    pub(crate) pending_delta: AtomicU64,
    pub(crate) prompt_tokens: AtomicU64,
    pub(crate) completion_tokens: AtomicU64,
    pub(crate) total_tokens: AtomicU64,
    pub(crate) cached_tokens: AtomicU64,
    pub(crate) last_access_sec: AtomicU64,

    pub(crate) key_len: AtomicU8,
    pub(crate) flags: AtomicU8,
    pub(crate) key_bytes: [AtomicU8; MAX_CONSUMER_KEY_LEN],
}

const _: () = assert!(size_of::<UsageSlot>() == 128);
const _: () = assert!(align_of::<UsageSlot>() == 64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordOutcome {
    pub(crate) needs_refill: bool,
    pub(crate) exhausted: bool,
}

pub struct SharedUsageArena {
    region: ContiguousPageRegion<UsageSlot>,
    slot_mask: usize,
    initial_local_quota: i64,
    pub(crate) refill_watermark: i64,
}

impl SharedUsageArena {
    pub fn new(ledger_slots: usize, initial_local_quota: i64, refill_watermark: i64) -> Self {
        let slots = ledger_slots.next_power_of_two().max(64);
        let region = ContiguousPageRegion::with_min_elements(slots);
        Self {
            region,
            slot_mask: slots - 1,
            initial_local_quota,
            refill_watermark,
        }
    }

    #[inline(always)]
    pub(crate) fn slots(&self) -> &[UsageSlot] {
        self.region.as_slice()
    }

    #[inline]
    fn write_cold_key(slot: &UsageSlot, key: &[u8]) {
        let len = key.len().min(MAX_CONSUMER_KEY_LEN);
        for (i, &b) in key[..len].iter().enumerate() {
            slot.key_bytes[i].store(b, Ordering::Relaxed);
        }
        slot.key_len.store(len as u8, Ordering::Release);
    }

    #[inline]
    pub(crate) fn record(
        &self,
        consumer_hash: u64,
        consumer_key: &[u8],
        usage: TokenUsage,
        now_sec: u64,
    ) -> RecordOutcome {
        let slice = self.region.as_slice();
        let base = (consumer_hash as usize) & self.slot_mask;

        let mut victim_idx = base;
        let mut oldest_sec = u64::MAX;

        for step in 0..MAX_PROBE {
            let idx = (base + step) & self.slot_mask;
            // SAFETY: `idx = (base + step) & self.slot_mask < slots <= slice.len()`.
            let slot = unsafe { slice.get_unchecked(idx) };
            let cur = slot.consumer_hash.load(Ordering::Relaxed);

            if cur == consumer_hash {
                return self.update_existing_slot(slot, usage, now_sec);
            }

            if cur == 0 {
                match slot.consumer_hash.compare_exchange(
                    0,
                    consumer_hash,
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        Self::write_cold_key(slot, consumer_key);
                        slot.local_remaining
                            .store(self.initial_local_quota, Ordering::Relaxed);
                        slot.flags.store(FLAG_NEEDS_REFILL, Ordering::Relaxed);
                        return self.update_existing_slot(slot, usage, now_sec);
                    }
                    Err(actual) if actual == consumer_hash => {
                        return self.update_existing_slot(slot, usage, now_sec);
                    }
                    Err(_) => {}
                }
            }

            let seen_sec = slot.last_access_sec.load(Ordering::Relaxed);
            if seen_sec < oldest_sec {
                oldest_sec = seen_sec;
                victim_idx = idx;
            }
        }

        // SAFETY: `victim_idx` is bounded by `& self.slot_mask < slots <= slice.len()`.
        let slot = unsafe { slice.get_unchecked(victim_idx) };
        slot.consumer_hash.store(consumer_hash, Ordering::Relaxed);
        Self::write_cold_key(slot, consumer_key);
        let rem = self
            .initial_local_quota
            .saturating_sub(usage.total_tokens as i64);
        slot.local_remaining.store(rem, Ordering::Relaxed);
        slot.pending_delta
            .store(usage.total_tokens, Ordering::Relaxed);
        slot.prompt_tokens
            .store(usage.prompt_tokens, Ordering::Relaxed);
        slot.completion_tokens
            .store(usage.completion_tokens, Ordering::Relaxed);
        slot.total_tokens
            .store(usage.total_tokens, Ordering::Relaxed);
        slot.cached_tokens
            .store(usage.cached_prompt_tokens, Ordering::Relaxed);
        slot.last_access_sec.store(now_sec, Ordering::Relaxed);
        slot.flags.store(FLAG_NEEDS_REFILL, Ordering::Relaxed);

        RecordOutcome {
            needs_refill: rem <= self.refill_watermark,
            exhausted: rem <= 0,
        }
    }

    #[inline(always)]
    fn update_existing_slot(
        &self,
        slot: &UsageSlot,
        usage: TokenUsage,
        now_sec: u64,
    ) -> RecordOutcome {
        let prev_rem = slot
            .local_remaining
            .fetch_sub(usage.total_tokens as i64, Ordering::Relaxed);
        let new_rem = prev_rem.saturating_sub(usage.total_tokens as i64);
        slot.pending_delta
            .fetch_add(usage.total_tokens, Ordering::Relaxed);
        slot.prompt_tokens
            .fetch_add(usage.prompt_tokens, Ordering::Relaxed);
        slot.completion_tokens
            .fetch_add(usage.completion_tokens, Ordering::Relaxed);
        slot.total_tokens
            .fetch_add(usage.total_tokens, Ordering::Relaxed);
        slot.cached_tokens
            .fetch_add(usage.cached_prompt_tokens, Ordering::Relaxed);
        slot.last_access_sec.store(now_sec, Ordering::Relaxed);

        let needs_refill = new_rem <= self.refill_watermark;
        if needs_refill {
            slot.flags.fetch_or(FLAG_NEEDS_REFILL, Ordering::Relaxed);
        }
        let exhausted = new_rem <= 0 && (slot.flags.load(Ordering::Relaxed) & FLAG_EXHAUSTED) != 0;

        RecordOutcome {
            needs_refill,
            exhausted,
        }
    }

    #[cfg(test)]
    pub(crate) fn read_consumer(&self, consumer_id: &str) -> Option<(u64, u64, u64, u64, i64)> {
        let hash = fnv1a_64(consumer_id.as_bytes());
        let slice = self.region.as_slice();
        let base = (hash as usize) & self.slot_mask;

        for step in 0..MAX_PROBE {
            let idx = (base + step) & self.slot_mask;
            let slot = &slice[idx];
            let cur = slot.consumer_hash.load(Ordering::Relaxed);
            if cur == hash {
                return Some((
                    slot.prompt_tokens.load(Ordering::Relaxed),
                    slot.completion_tokens.load(Ordering::Relaxed),
                    slot.total_tokens.load(Ordering::Relaxed),
                    slot.cached_tokens.load(Ordering::Relaxed),
                    slot.local_remaining.load(Ordering::Relaxed),
                ));
            }
            if cur == 0 {
                return None;
            }
        }
        None
    }

    pub(crate) fn read_slot_key<'a>(
        slot: &UsageSlot,
        out: &'a mut [u8; MAX_CONSUMER_KEY_LEN],
    ) -> &'a str {
        let len = (slot.key_len.load(Ordering::Acquire) as usize).min(MAX_CONSUMER_KEY_LEN);
        for (i, dst) in out[..len].iter_mut().enumerate() {
            *dst = slot.key_bytes[i].load(Ordering::Relaxed);
        }
        std::str::from_utf8(&out[..len]).unwrap_or("anonymous")
    }
}
