use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BUCKET_5H_SECS: u64 = 18_000;
const BUCKET_7D_SECS: u64 = 604_800;
const MAX_SAFE_BUCKET: u64 = (u32::MAX - 2) as u64;

static COARSE_SECS: AtomicU64 = AtomicU64::new(0);
static COARSE_MILLIS: AtomicU64 = AtomicU64::new(0);
static BUCKET_5H: AtomicU32 = AtomicU32::new(0);
static BUCKET_7D: AtomicU32 = AtomicU32::new(0);
static CLOCK_INIT: Once = Once::new();

const TSC_UNINIT: u64 = 0;
const TSC_FALLBACK: u64 = 1;

static TSC_MULT_Q32: AtomicU64 = AtomicU64::new(TSC_UNINIT);
static TSC_BASE_TICKS: AtomicU64 = AtomicU64::new(0);
static TSC_BASE_UNIX_NS: AtomicU64 = AtomicU64::new(0);

struct EpochAnchor {
    base_unix_nanos: u64,
    base_instant: Instant,
}

static ANCHOR: OnceLock<EpochAnchor> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTimestamp(u64);

#[inline(always)]
fn read_hw_ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: `rdtsc` is baseline on all x86-64 CPUs.
        unsafe { core::arch::x86_64::_rdtsc() }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let val: u64;
        // SAFETY: `cntvct_el0` is readable from EL0 on Linux aarch64.
        unsafe {
            core::arch::asm!("mrs {}, cntvct_el0", out(reg) val, options(nomem, nostack, preserves_flags));
        }
        val
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        0
    }
}

#[cold]
#[inline(never)]
pub fn init_clock() {
    CLOCK_INIT.call_once(|| {
        let base_instant = Instant::now();
        let base_unix_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let _ = ANCHOR.set(EpochAnchor {
            base_unix_nanos,
            base_instant,
        });

        let init_secs = base_unix_nanos / 1_000_000_000;
        COARSE_SECS.store(init_secs, Ordering::Relaxed);
        COARSE_MILLIS.store(base_unix_nanos / 1_000_000, Ordering::Relaxed);
        BUCKET_5H.store(
            (init_secs / BUCKET_5H_SECS).min(MAX_SAFE_BUCKET) as u32,
            Ordering::Relaxed,
        );
        BUCKET_7D.store(
            (init_secs / BUCKET_7D_SECS).min(MAX_SAFE_BUCKET) as u32,
            Ordering::Relaxed,
        );

        let calibrated: Option<(u64, u64)> = {
            #[cfg(target_arch = "aarch64")]
            {
                let freq: u64;
                // SAFETY: `cntfrq_el0` is readable from EL0 on Linux aarch64.
                unsafe {
                    core::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq, options(nomem, nostack, preserves_flags));
                }
                if freq == 0 {
                    None
                } else {
                    let mult = ((1_000_000_000u128 << 32) / freq as u128) as u64;
                    (mult > TSC_FALLBACK).then(|| (mult, read_hw_ticks()))
                }
            }
            #[cfg(target_arch = "x86_64")]
            {
                let invariant = core::arch::x86_64::__cpuid(0x8000_0000).eax >= 0x8000_0007
                    && (core::arch::x86_64::__cpuid(0x8000_0007).edx & (1 << 8)) != 0;
                if !invariant {
                    None
                } else {
                    let t0_inst = Instant::now();
                    let t0_tsc = read_hw_ticks();
                    std::thread::sleep(Duration::from_millis(5));
                    let t1_inst = Instant::now();
                    let t1_tsc = read_hw_ticks();
                    let delta_ns = t1_inst.duration_since(t0_inst).as_nanos();
                    let delta_ticks = t1_tsc.wrapping_sub(t0_tsc) as u128;
                    if delta_ns < 1_000_000 || delta_ticks < 10_000 {
                        None
                    } else {
                        let mult = ((delta_ns << 32) / delta_ticks) as u64;
                        (mult > TSC_FALLBACK).then_some((mult, t0_tsc))
                    }
                }
            }
            #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
            {
                None
            }
        };

        if let Some((mult, base_ticks)) = calibrated {
            TSC_BASE_TICKS.store(base_ticks, Ordering::Relaxed);
            TSC_BASE_UNIX_NS.store(base_unix_nanos, Ordering::Relaxed);
            // Release pairs with Acquire in `fast_clock_slow` so base fields are visible once `mult > TSC_FALLBACK`.
            TSC_MULT_Q32.store(mult, Ordering::Release);
        } else {
            TSC_MULT_Q32.store(TSC_FALLBACK, Ordering::Release);
        }

        let _ = std::thread::Builder::new()
            .name("velda-clock".to_string())
            .spawn(|| {
                crate::hardware::set_current_thread_idle_priority();
                loop {
                    let dur = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default();
                    let secs = dur.as_secs();
                    COARSE_SECS.store(secs, Ordering::Relaxed);
                    COARSE_MILLIS.store(dur.as_millis() as u64, Ordering::Relaxed);
                    BUCKET_5H.store(
                        (secs / BUCKET_5H_SECS).min(MAX_SAFE_BUCKET) as u32,
                        Ordering::Relaxed,
                    );
                    BUCKET_7D.store(
                        (secs / BUCKET_7D_SECS).min(MAX_SAFE_BUCKET) as u32,
                        Ordering::Relaxed,
                    );
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
    });
}

#[inline(always)]
pub fn coarse_sec() -> u64 {
    let sec = COARSE_SECS.load(Ordering::Relaxed);
    if sec != 0 {
        return sec;
    }
    init_clock();
    COARSE_SECS.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn coarse_millis() -> u64 {
    let ms = COARSE_MILLIS.load(Ordering::Relaxed);
    if ms != 0 {
        return ms;
    }
    init_clock();
    COARSE_MILLIS.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn bucket_5h() -> u32 {
    let b = BUCKET_5H.load(Ordering::Relaxed);
    if b != 0 {
        return b;
    }
    init_clock();
    BUCKET_5H.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn bucket_7d() -> u32 {
    let b = BUCKET_7D.load(Ordering::Relaxed);
    if b != 0 {
        return b;
    }
    init_clock();
    BUCKET_7D.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn now_unix_nanos() -> u64 {
    let anchor = match ANCHOR.get() {
        Some(a) => a,
        None => {
            init_clock();
            ANCHOR.get().expect("clock anchor initialized")
        }
    };
    let now = Instant::now();
    if now >= anchor.base_instant {
        anchor
            .base_unix_nanos
            .saturating_add((now - anchor.base_instant).as_nanos() as u64)
    } else {
        anchor
            .base_unix_nanos
            .saturating_sub((anchor.base_instant - now).as_nanos() as u64)
    }
}

#[cold]
#[inline(never)]
fn fast_clock_slow(start: Option<u64>) -> u64 {
    let mut mult = TSC_MULT_Q32.load(Ordering::Acquire);
    if mult == TSC_UNINIT {
        init_clock();
        mult = TSC_MULT_Q32.load(Ordering::Acquire);
    }
    match (start, mult > TSC_FALLBACK) {
        (None, true) => read_hw_ticks(),
        (None, false) => now_unix_nanos(),
        (Some(s), true) => {
            let delta = read_hw_ticks().wrapping_sub(s);
            (((delta as u128) * (mult as u128)) >> 32) as u64
        }
        (Some(s), false) => now_unix_nanos().saturating_sub(s),
    }
}

#[inline(always)]
pub fn fast_now() -> FastTimestamp {
    if TSC_MULT_Q32.load(Ordering::Relaxed) > TSC_FALLBACK {
        return FastTimestamp(read_hw_ticks());
    }
    FastTimestamp(fast_clock_slow(None))
}

#[inline(always)]
pub fn fast_elapsed_ns(start: FastTimestamp) -> u64 {
    let mult = TSC_MULT_Q32.load(Ordering::Relaxed);
    if mult > TSC_FALLBACK {
        let delta = read_hw_ticks().wrapping_sub(start.0);
        return (((delta as u128) * (mult as u128)) >> 32) as u64;
    }
    fast_clock_slow(Some(start.0))
}

#[inline(always)]
pub fn fast_to_unix_nanos(ts: FastTimestamp) -> u64 {
    let mult = TSC_MULT_Q32.load(Ordering::Relaxed);
    if mult > TSC_FALLBACK {
        let base_ticks = TSC_BASE_TICKS.load(Ordering::Relaxed);
        let base_ns = TSC_BASE_UNIX_NS.load(Ordering::Relaxed);
        let delta_ns = (((ts.0.abs_diff(base_ticks) as u128) * (mult as u128)) >> 32) as u64;
        return if ts.0 >= base_ticks {
            base_ns.saturating_add(delta_ns)
        } else {
            base_ns.saturating_sub(delta_ns)
        };
    }
    ts.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coarse_clock() {
        init_clock();
        let sec = coarse_sec();
        assert!(sec > 1_700_000_000);
        assert!(coarse_millis() >= sec * 1_000);
    }

    #[test]
    fn now_unix_nanos_monotonic() {
        let n1 = now_unix_nanos();
        std::thread::sleep(Duration::from_millis(2));
        let n2 = now_unix_nanos();
        assert!(n1 > 1_700_000_000_000_000_000);
        assert!(n2.saturating_sub(n1) >= 1_500_000);
    }

    #[test]
    fn fast_tsc_clock() {
        init_clock();
        let t0 = fast_now();
        std::thread::sleep(Duration::from_millis(2));
        let elapsed = fast_elapsed_ns(t0);
        assert!(
            (1_500_000..100_000_000).contains(&elapsed),
            "elapsed={elapsed}"
        );
        let unix_ns = fast_to_unix_nanos(t0);
        let ref_ns = now_unix_nanos();
        assert!(
            unix_ns.abs_diff(ref_ns) < 50_000_000,
            "unix_ns={unix_ns} ref={ref_ns}"
        );
    }
}
