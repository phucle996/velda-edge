#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use velda_connection_pool::PoolableResource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllocSnapshot {
    pub alloc_count: u64,
    pub dealloc_count: u64,
    pub bytes_allocated: u64,
    pub bytes_deallocated: u64,
}

impl AllocSnapshot {
    pub fn net_bytes(&self) -> i64 {
        self.bytes_allocated as i64 - self.bytes_deallocated as i64
    }

    pub fn net_allocs(&self) -> i64 {
        self.alloc_count as i64 - self.dealloc_count as i64
    }
}

pub struct CountingAllocator {
    alloc_count: AtomicU64,
    dealloc_count: AtomicU64,
    bytes_allocated: AtomicU64,
    bytes_deallocated: AtomicU64,
}

impl CountingAllocator {
    pub const fn new() -> Self {
        Self {
            alloc_count: AtomicU64::new(0),
            dealloc_count: AtomicU64::new(0),
            bytes_allocated: AtomicU64::new(0),
            bytes_deallocated: AtomicU64::new(0),
        }
    }

    pub fn reset(&self) {
        self.alloc_count.store(0, Ordering::SeqCst);
        self.dealloc_count.store(0, Ordering::SeqCst);
        self.bytes_allocated.store(0, Ordering::SeqCst);
        self.bytes_deallocated.store(0, Ordering::SeqCst);
    }

    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.alloc_count.load(Ordering::SeqCst),
            self.bytes_allocated.load(Ordering::SeqCst),
        )
    }

    pub fn detailed_snapshot(&self) -> AllocSnapshot {
        AllocSnapshot {
            alloc_count: self.alloc_count.load(Ordering::SeqCst),
            dealloc_count: self.dealloc_count.load(Ordering::SeqCst),
            bytes_allocated: self.bytes_allocated.load(Ordering::SeqCst),
            bytes_deallocated: self.bytes_deallocated.load(Ordering::SeqCst),
        }
    }
}

// SAFETY: Delegates directly to `std::alloc::System` with identical layout and pointer contracts.
#[allow(clippy::all)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.alloc_count.fetch_add(1, Ordering::Relaxed);
        self.bytes_allocated
            .fetch_add(layout.size() as u64, Ordering::Relaxed);
        // SAFETY: Caller guarantees `layout` has non-zero size per `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.dealloc_count.fetch_add(1, Ordering::Relaxed);
        self.bytes_deallocated
            .fetch_add(layout.size() as u64, Ordering::Relaxed);
        // SAFETY: Caller guarantees `ptr` was allocated by `System` with matching `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

pub fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_duration(dur: Duration) -> String {
    let nanos = dur.as_nanos();
    if nanos < 1_000 {
        format!("{nanos} ns")
    } else if nanos < 1_000_000 {
        format!("{:.2} µs", nanos as f64 / 1_000.0)
    } else if nanos < 1_000_000_000 {
        format!("{:.2} ms", nanos as f64 / 1_000_000.0)
    } else {
        format!("{:.2} s", dur.as_secs_f64())
    }
}

pub fn calculate_big_o(results: &[(usize, Duration)]) -> (String, f64) {
    if results.len() < 2 {
        return ("O(1)".to_string(), 0.0);
    }

    let (n1, t1) = (results[0].0 as f64, results[0].1.as_nanos() as f64);
    let (n2, t2) = (
        results[results.len() - 1].0 as f64,
        results[results.len() - 1].1.as_nanos() as f64,
    );

    if n1 <= 0.0 || n2 <= n1 || t1 <= 0.0 || t2 <= 0.0 {
        return ("O(1)".to_string(), 0.0);
    }

    let alpha = (t2 / t1).ln() / (n2 / n1).ln();

    let notation = if alpha < 0.25 {
        "O(1)"
    } else if alpha < 0.75 {
        "O(log N)"
    } else if alpha < 1.25 {
        "O(N)"
    } else if alpha < 1.75 {
        "O(N log N)"
    } else {
        "O(N²)"
    };

    (notation.to_string(), alpha)
}

#[derive(Debug)]
pub struct BenchResource {
    pub peer: (u128, u16),
    pub created_at_ms: u64,
    pub last_used_ms: u64,
    pub healthy: Arc<AtomicBool>,
}

impl BenchResource {
    pub fn new(peer: (u128, u16)) -> Self {
        let now = velda_core::clock::coarse_millis();
        Self {
            peer,
            created_at_ms: now,
            last_used_ms: now,
            healthy: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl PoolableResource for BenchResource {
    fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    fn last_used_at_ms(&self) -> u64 {
        self.last_used_ms
    }

    fn touch(&mut self) {
        self.last_used_ms = velda_core::clock::coarse_millis();
    }

    fn touch_at_ms(&mut self, now_ms: u64) {
        self.last_used_ms = now_ms;
    }

    fn close(&mut self) {
        self.healthy.store(false, Ordering::Release);
    }
}
