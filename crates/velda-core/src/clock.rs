use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static COARSE_SECS: AtomicU64 = AtomicU64::new(0);
static COARSE_MILLIS: AtomicU64 = AtomicU64::new(0);
static CLOCK_INIT: Once = Once::new();

const TSC_UNINIT: u64 = 0;
const TSC_FALLBACK: u64 = 1;

static TSC_MULT_Q32: AtomicU64 = AtomicU64::new(TSC_UNINIT);
static TSC_BASE_TICKS: AtomicU64 = AtomicU64::new(0);
static TSC_BASE_UNIX_NS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTimestamp(u64);

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn has_invariant_tsc() -> bool {
    let max_ext = core::arch::x86_64::__cpuid(0x8000_0000).eax;
    if max_ext < 0x8000_0007 {
        return false;
    }
    (core::arch::x86_64::__cpuid(0x8000_0007).edx & (1 << 8)) != 0
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn read_hw_ticks() -> u64 {
    // SAFETY: `rdtsc` is baseline on all x86-64 CPUs.
    unsafe { core::arch::x86_64::_rdtsc() }
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn has_invariant_tsc() -> bool {
    true
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn read_hw_ticks() -> u64 {
    let val: u64;
    // SAFETY: `cntvct_el0` is readable from EL0 on Linux aarch64.
    unsafe {
        core::arch::asm!("mrs {}, cntvct_el0", out(reg) val, options(nomem, nostack, preserves_flags));
    }
    val
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
#[inline(always)]
fn has_invariant_tsc() -> bool {
    false
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
#[inline(always)]
fn read_hw_ticks() -> u64 {
    0
}

#[cfg(target_arch = "aarch64")]
fn calibrate_hw_tsc(base_unix_ns: u64) -> Option<(u64, u64, u64)> {
    let freq: u64;
    // SAFETY: `cntfrq_el0` is readable from EL0 on Linux aarch64.
    unsafe {
        core::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq, options(nomem, nostack, preserves_flags));
    }
    if freq == 0 {
        return None;
    }
    let mult = ((1_000_000_000u128 << 32) / freq as u128) as u64;
    if mult <= TSC_FALLBACK {
        return None;
    }
    Some((mult, read_hw_ticks(), base_unix_ns))
}

#[cfg(not(target_arch = "aarch64"))]
fn calibrate_hw_tsc(base_unix_ns: u64) -> Option<(u64, u64, u64)> {
    if !has_invariant_tsc() {
        return None;
    }
    let t0_inst = Instant::now();
    let t0_tsc = read_hw_ticks();
    std::thread::sleep(Duration::from_millis(5));
    let t1_inst = Instant::now();
    let t1_tsc = read_hw_ticks();

    let delta_ns = t1_inst.duration_since(t0_inst).as_nanos();
    let delta_ticks = t1_tsc.wrapping_sub(t0_tsc) as u128;
    if delta_ns < 1_000_000 || delta_ticks < 10_000 {
        return None;
    }
    let mult = ((delta_ns << 32) / delta_ticks) as u64;
    if mult <= TSC_FALLBACK {
        return None;
    }
    Some((mult, t0_tsc, base_unix_ns))
}

struct EpochAnchor {
    base_unix_nanos: u64,
    base_instant: Instant,
}

static ANCHOR: OnceLock<EpochAnchor> = OnceLock::new();

fn build_anchor(base_instant: Instant) -> EpochAnchor {
    let base_unix_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    EpochAnchor {
        base_unix_nanos,
        base_instant,
    }
}

pub fn init_clock() {
    CLOCK_INIT.call_once(|| {
        let anchor = build_anchor(Instant::now());
        let sys_now = anchor.base_unix_nanos;
        let _ = ANCHOR.set(anchor);

        COARSE_SECS.store(sys_now / 1_000_000_000, Ordering::Relaxed);
        COARSE_MILLIS.store(sys_now / 1_000_000, Ordering::Relaxed);

        if let Some((mult, base_ticks, base_ns)) = calibrate_hw_tsc(sys_now) {
            TSC_BASE_TICKS.store(base_ticks, Ordering::Relaxed);
            TSC_BASE_UNIX_NS.store(base_ns, Ordering::Relaxed);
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
                    COARSE_SECS.store(dur.as_secs(), Ordering::Relaxed);
                    COARSE_MILLIS.store(dur.as_millis() as u64, Ordering::Relaxed);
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
    init_and_load_coarse_sec()
}

#[inline(always)]
pub fn coarse_millis() -> u64 {
    let ms = COARSE_MILLIS.load(Ordering::Relaxed);
    if ms != 0 {
        return ms;
    }
    init_and_load_coarse_millis()
}

#[cold]
#[inline(never)]
fn init_and_load_coarse_sec() -> u64 {
    init_clock();
    COARSE_SECS.load(Ordering::Relaxed)
}

#[cold]
#[inline(never)]
fn init_and_load_coarse_millis() -> u64 {
    init_clock();
    COARSE_MILLIS.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn instant_to_unix_nanos(instant: Instant) -> u64 {
    let anchor = ANCHOR.get_or_init(|| build_anchor(instant));
    if instant >= anchor.base_instant {
        let delta = (instant - anchor.base_instant).as_nanos() as u64;
        anchor.base_unix_nanos.saturating_add(delta)
    } else {
        let delta = (anchor.base_instant - instant).as_nanos() as u64;
        anchor.base_unix_nanos.saturating_sub(delta)
    }
}

#[inline(always)]
pub fn now_unix_nanos() -> u64 {
    instant_to_unix_nanos(Instant::now())
}

#[cold]
#[inline(never)]
fn fast_now_cold() -> u64 {
    if TSC_MULT_Q32.load(Ordering::Acquire) == TSC_UNINIT {
        init_clock();
    }
    if TSC_MULT_Q32.load(Ordering::Acquire) > TSC_FALLBACK {
        read_hw_ticks()
    } else {
        now_unix_nanos()
    }
}

#[cold]
#[inline(never)]
fn fast_elapsed_ns_cold(start: FastTimestamp) -> u64 {
    let mult = TSC_MULT_Q32.load(Ordering::Acquire);
    if mult > TSC_FALLBACK {
        let delta = read_hw_ticks().wrapping_sub(start.0);
        return (((delta as u128) * (mult as u128)) >> 32) as u64;
    }
    now_unix_nanos().saturating_sub(start.0)
}

#[inline(always)]
pub fn fast_now() -> FastTimestamp {
    if TSC_MULT_Q32.load(Ordering::Relaxed) > TSC_FALLBACK {
        return FastTimestamp(read_hw_ticks());
    }
    FastTimestamp(fast_now_cold())
}

#[inline(always)]
pub fn fast_elapsed_ns(start: FastTimestamp) -> u64 {
    let mult = TSC_MULT_Q32.load(Ordering::Relaxed);
    if mult > TSC_FALLBACK {
        let delta = read_hw_ticks().wrapping_sub(start.0);
        return (((delta as u128) * (mult as u128)) >> 32) as u64;
    }
    fast_elapsed_ns_cold(start)
}

#[inline(always)]
pub fn fast_to_unix_nanos(ts: FastTimestamp) -> u64 {
    let mult = TSC_MULT_Q32.load(Ordering::Relaxed);
    if mult > TSC_FALLBACK {
        let base_ticks = TSC_BASE_TICKS.load(Ordering::Relaxed);
        let base_ns = TSC_BASE_UNIX_NS.load(Ordering::Relaxed);
        if ts.0 >= base_ticks {
            let delta = ts.0 - base_ticks;
            return base_ns.saturating_add((((delta as u128) * (mult as u128)) >> 32) as u64);
        } else {
            let delta = base_ticks - ts.0;
            return base_ns.saturating_sub((((delta as u128) * (mult as u128)) >> 32) as u64);
        }
    }
    ts.0
}

#[inline(always)]
pub fn coarse_instant() -> Instant {
    let ms = coarse_millis();
    let anchor = ANCHOR.get_or_init(|| build_anchor(Instant::now()));
    let base_ms = anchor.base_unix_nanos / 1_000_000;
    let delta_ms = ms.saturating_sub(base_ms);
    anchor.base_instant + Duration::from_millis(delta_ms)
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
    fn precision_nanos() {
        let t1 = Instant::now();
        let nano1 = instant_to_unix_nanos(t1);
        assert!(nano1 > 1_700_000_000_000_000_000);

        std::thread::sleep(Duration::from_millis(2));

        let t2 = Instant::now();
        let nano2 = instant_to_unix_nanos(t2);
        assert!(nano2 > nano1);
        assert!(nano2 - nano1 >= 1_500_000);
    }

    #[test]
    fn now_unix_nanos_monotonic() {
        let n1 = now_unix_nanos();
        let n2 = now_unix_nanos();
        assert!(n2 >= n1);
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
