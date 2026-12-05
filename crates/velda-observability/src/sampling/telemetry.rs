use super::state::{THRESHOLD_ALWAYS, keep_threshold, rate_to_threshold};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetrySampling {
    pub threshold: u64,
}

impl TelemetrySampling {
    #[inline(always)]
    pub const fn off() -> Self {
        Self { threshold: 0 }
    }

    #[inline(always)]
    pub const fn always() -> Self {
        Self {
            threshold: THRESHOLD_ALWAYS,
        }
    }

    #[inline]
    pub fn from_rate(rate: f64) -> Self {
        Self {
            threshold: rate_to_threshold(rate),
        }
    }

    #[inline(always)]
    pub fn should_sample(&self) -> bool {
        if self.threshold == 0 {
            return false;
        }
        if self.threshold == THRESHOLD_ALWAYS {
            return true;
        }
        keep_threshold(self.threshold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampling::state::seed_worker;

    #[test]
    fn off_and_always() {
        seed_worker(1);
        let off = TelemetrySampling::off();
        let always = TelemetrySampling::always();
        for _ in 0..10_000 {
            assert!(!off.should_sample());
            assert!(always.should_sample());
        }
    }

    #[test]
    fn fractional_rate() {
        seed_worker(4);
        let s = TelemetrySampling::from_rate(0.05);
        let n = 100_000u64;
        let kept = (0..n).filter(|_| s.should_sample()).count() as f64;
        let observed = kept / n as f64;
        assert!(
            (observed - 0.05).abs() < 0.003,
            "expected ~0.05, got {observed}"
        );
    }
}
