use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);

pub struct BenchAllocator;

// SAFETY: Delegates directly to std::alloc::System with optional relaxed atomic accounting.
unsafe impl GlobalAlloc for BenchAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

pub fn pin_to_core(core_id: usize) {
    #[cfg(target_os = "linux")]
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_ZERO(&mut set);
        libc::CPU_SET(core_id, &mut set);
        let _ = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = core_id;
}

#[inline]
pub fn monotonic_raw_ns() -> u64 {
    #[cfg(target_os = "linux")]
    unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &mut ts);
        (ts.tv_sec as u64) * 1_000_000_000 + (ts.tv_nsec as u64)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

#[derive(Debug, Clone)]
pub struct BenchResult {
    pub name: String,
    pub p50_ns: f64,
    pub p95_ns: f64,
    pub p99_ns: f64,
    pub ops_per_sec: f64,
    pub allocs_per_op: f64,
    pub bytes_per_op: f64,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn measure<R>(
    name: impl Into<String>,
    samples: usize,
    batch: usize,
    mut op: impl FnMut() -> R,
) -> BenchResult {
    let samples = samples.max(5);
    let batch = batch.max(1);

    COUNTING.store(false, Ordering::SeqCst);
    for _ in 0..(samples / 5).max(3) {
        for _ in 0..batch {
            black_box(op());
        }
    }

    let mut timings = Vec::with_capacity(samples);
    for _ in 0..samples {
        let t0 = monotonic_raw_ns();
        for _ in 0..batch {
            black_box(op());
        }
        let t1 = monotonic_raw_ns();
        timings.push(t1.saturating_sub(t0) as f64 / batch as f64);
    }

    let alloc_iters = batch.min(4096);
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    for _ in 0..alloc_iters {
        black_box(op());
    }
    COUNTING.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let bytes = ALLOC_BYTES.load(Ordering::SeqCst);

    timings.sort_by(|a, b| a.total_cmp(b));
    let p50 = percentile(&timings, 0.50);
    let p95 = percentile(&timings, 0.95);
    let p99 = percentile(&timings, 0.99);

    BenchResult {
        name: name.into(),
        p50_ns: p50,
        p95_ns: p95,
        p99_ns: p99,
        ops_per_sec: if p50 > 0.0 { 1e9 / p50 } else { 0.0 },
        allocs_per_op: allocs as f64 / alloc_iters as f64,
        bytes_per_op: bytes as f64 / alloc_iters as f64,
    }
}

pub fn measure_batched<T, R>(
    name: impl Into<String>,
    samples: usize,
    batch: usize,
    mut setup: impl FnMut() -> T,
    mut op: impl FnMut(T) -> R,
) -> BenchResult {
    let samples = samples.max(5);
    let batch = batch.max(1);

    COUNTING.store(false, Ordering::SeqCst);
    let mut inputs = Vec::with_capacity(batch);
    let mut outputs = Vec::with_capacity(batch);

    for _ in 0..(samples / 5).max(2) {
        inputs.clear();
        outputs.clear();
        for _ in 0..batch {
            inputs.push(setup());
        }
        for item in inputs.drain(..) {
            outputs.push(black_box(op(item)));
        }
    }

    let mut timings = Vec::with_capacity(samples);
    for _ in 0..samples {
        inputs.clear();
        outputs.clear();
        for _ in 0..batch {
            inputs.push(setup());
        }
        let t0 = monotonic_raw_ns();
        for item in inputs.drain(..) {
            outputs.push(black_box(op(item)));
        }
        let t1 = monotonic_raw_ns();
        timings.push(t1.saturating_sub(t0) as f64 / batch as f64);
    }

    let alloc_iters = batch.min(1024);
    inputs.clear();
    outputs.clear();
    for _ in 0..alloc_iters {
        inputs.push(setup());
    }
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    for item in inputs.drain(..) {
        outputs.push(black_box(op(item)));
    }
    COUNTING.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    outputs.clear();

    timings.sort_by(|a, b| a.total_cmp(b));
    let p50 = percentile(&timings, 0.50);
    let p95 = percentile(&timings, 0.95);
    let p99 = percentile(&timings, 0.99);

    BenchResult {
        name: name.into(),
        p50_ns: p50,
        p95_ns: p95,
        p99_ns: p99,
        ops_per_sec: if p50 > 0.0 { 1e9 / p50 } else { 0.0 },
        allocs_per_op: allocs as f64 / alloc_iters as f64,
        bytes_per_op: bytes as f64 / alloc_iters as f64,
    }
}

pub fn format_ns(ns: f64) -> String {
    if ns >= 1_000_000.0 {
        format!("{:.2} ms", ns / 1_000_000.0)
    } else if ns >= 1_000.0 {
        format!("{:.2} µs", ns / 1_000.0)
    } else {
        format!("{:.2} ns", ns)
    }
}

pub fn format_ops(ops: f64) -> String {
    if ops >= 1_000_000.0 {
        format!("{:.2} M/s", ops / 1_000_000.0)
    } else if ops >= 1_000.0 {
        format!("{:.2} K/s", ops / 1_000.0)
    } else {
        format!("{:.0} /s", ops)
    }
}

pub fn format_bytes_f(b: f64) -> String {
    if b == 0.0 {
        "0 B".into()
    } else if b >= 1_048_576.0 {
        format!("{:.1} MiB", b / 1_048_576.0)
    } else if b >= 1_024.0 {
        format!("{:.1} KiB", b / 1_024.0)
    } else {
        format!("{:.0} B", b)
    }
}

pub fn print_markdown_table(title: &str, results: &[BenchResult]) {
    println!("## {title}\n");
    println!("| Benchmark | p50 | p95 | p99 | Throughput (p50) | Allocs/op | Bytes/op |");
    println!("| :--- | ---: | ---: | ---: | ---: | ---: | ---: |");
    for r in results {
        println!(
            "| {} | {} | {} | {} | {} | {:.2} | {} |",
            r.name,
            format_ns(r.p50_ns),
            format_ns(r.p95_ns),
            format_ns(r.p99_ns),
            format_ops(r.ops_per_sec),
            r.allocs_per_op,
            format_bytes_f(r.bytes_per_op),
        );
    }
    println!();
}
