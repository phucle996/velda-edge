use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static COARSE_SECS: AtomicU64 = AtomicU64::new(0);
static COARSE_MILLIS: AtomicU64 = AtomicU64::new(0);
static CLOCK_INIT: Once = Once::new();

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
}
