use crate::pre_upstream::rate_limit::validation::RateLimitAlgorithm;

pub const TOKEN_SCALE: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateDecision {
    pub allowed: bool,
    pub remaining: u64,
    pub in_overdraft: bool,
    pub retry_after_secs: u64,
}

#[inline]
pub const fn effective_capacity_with_grace(burst_capacity: u64, overdraft_percent: u8) -> u64 {
    let grace = burst_capacity.saturating_mul(overdraft_percent as u64) / 100;
    burst_capacity.saturating_add(grace)
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_bucket_consume(
    algo: RateLimitAlgorithm,
    rate_per_second: u64,
    burst_capacity: u64,
    overdraft_percent: u8,
    now_ms: u64,
    requested: u64,
    bucket: &mut BucketAccountingState,
) -> (RateDecision, u64) {
    let hard_cap = burst_capacity.max(1);
    let eff_cap = effective_capacity_with_grace(hard_cap, overdraft_percent);
    let now_ms = now_ms.max(bucket.last_ms);

    match algo {
        RateLimitAlgorithm::TokenBucket => {
            let rate = rate_per_second.max(1);
            let epoch = now_ms / 1000;
            if bucket.epoch_sec < epoch {
                bucket.epoch_sec = epoch;
            }
            let elapsed_ms = now_ms.saturating_sub(bucket.last_ms);
            if elapsed_ms > 0 {
                let refill_milli = elapsed_ms.saturating_mul(rate);
                let max_milli = hard_cap.saturating_mul(TOKEN_SCALE);
                bucket.used_milli = bucket.used_milli.saturating_sub(refill_milli);
                let _ = max_milli;
                bucket.last_ms = now_ms;
            }

            let effective_used_tokens = bucket
                .used_milli
                .div_ceil(TOKEN_SCALE)
                .saturating_add(bucket.cluster_other_used);
            let avail_grace_tokens = eff_cap.saturating_sub(effective_used_tokens);
            if avail_grace_tokens == 0 {
                return (
                    RateDecision {
                        allowed: false,
                        remaining: 0,
                        in_overdraft: true,
                        retry_after_secs: 1,
                    },
                    0,
                );
            }

            let granted = requested.min(avail_grace_tokens).max(1);
            bucket.used_milli = bucket
                .used_milli
                .saturating_add(granted.saturating_mul(TOKEN_SCALE));

            let after_used = bucket
                .used_milli
                .div_ceil(TOKEN_SCALE)
                .saturating_add(bucket.cluster_other_used);
            let remaining = hard_cap.saturating_sub(after_used);
            let in_overdraft = after_used > hard_cap;

            (
                RateDecision {
                    allowed: true,
                    remaining,
                    in_overdraft,
                    retry_after_secs: 0,
                },
                granted,
            )
        }
        RateLimitAlgorithm::FixedWindow => {
            let epoch = now_ms / 1000;
            if bucket.epoch_sec < epoch {
                bucket.epoch_sec = epoch;
                bucket.used_milli = 0;
                bucket.prev_window_count = 0;
                bucket.cluster_other_used = 0;
                bucket.last_ms = now_ms;
            }
            let current_used =
                (bucket.used_milli / TOKEN_SCALE).saturating_add(bucket.cluster_other_used);
            let avail = eff_cap.saturating_sub(current_used);
            if avail == 0 {
                return (
                    RateDecision {
                        allowed: false,
                        remaining: 0,
                        in_overdraft: true,
                        retry_after_secs: 1,
                    },
                    0,
                );
            }

            let granted = requested.min(avail).max(1);
            bucket.used_milli = bucket
                .used_milli
                .saturating_add(granted.saturating_mul(TOKEN_SCALE));

            let after_used =
                (bucket.used_milli / TOKEN_SCALE).saturating_add(bucket.cluster_other_used);
            let remaining = hard_cap.saturating_sub(after_used);
            let in_overdraft = after_used > hard_cap;

            (
                RateDecision {
                    allowed: true,
                    remaining,
                    in_overdraft,
                    retry_after_secs: 0,
                },
                granted,
            )
        }
        RateLimitAlgorithm::SlidingWindow => {
            let epoch = now_ms / 1000;
            let offset_ms = now_ms % 1000;
            if bucket.epoch_sec < epoch {
                if epoch - bucket.epoch_sec == 1 {
                    bucket.prev_window_count = bucket.used_milli / TOKEN_SCALE;
                } else {
                    bucket.prev_window_count = 0;
                }
                bucket.used_milli = 0;
                bucket.cluster_other_used = 0;
                bucket.epoch_sec = epoch;
                bucket.last_ms = now_ms;
            }

            let prev_weight = 1000u64.saturating_sub(offset_ms);
            let weighted_prev = bucket.prev_window_count.saturating_mul(prev_weight) / 1000;
            let current_used = (bucket.used_milli / TOKEN_SCALE)
                .saturating_add(weighted_prev)
                .saturating_add(bucket.cluster_other_used);

            let avail = eff_cap.saturating_sub(current_used);
            if avail == 0 {
                return (
                    RateDecision {
                        allowed: false,
                        remaining: 0,
                        in_overdraft: true,
                        retry_after_secs: 1,
                    },
                    0,
                );
            }

            let granted = requested.min(avail).max(1);
            bucket.used_milli = bucket
                .used_milli
                .saturating_add(granted.saturating_mul(TOKEN_SCALE));

            let after_used = (bucket.used_milli / TOKEN_SCALE)
                .saturating_add(weighted_prev)
                .saturating_add(bucket.cluster_other_used);
            let remaining = hard_cap.saturating_sub(after_used);
            let in_overdraft = after_used > hard_cap;

            (
                RateDecision {
                    allowed: true,
                    remaining,
                    in_overdraft,
                    retry_after_secs: 0,
                },
                granted,
            )
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BucketAccountingState {
    pub used_milli: u64,
    pub prev_window_count: u64,
    pub last_ms: u64,
    pub epoch_sec: u64,
    pub cluster_other_used: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_bucket_overdraft_grace_allows_small_spike_then_blocks() {
        let mut st = BucketAccountingState {
            last_ms: 10_000,
            ..Default::default()
        };
        for i in 0..10 {
            let (dec, granted) = evaluate_bucket_consume(
                RateLimitAlgorithm::TokenBucket,
                10,
                10,
                20,
                10_000,
                1,
                &mut st,
            );
            assert!(dec.allowed, "request {i} should pass");
            assert!(!dec.in_overdraft);
            assert_eq!(granted, 1);
            assert_eq!(dec.remaining, (9 - i) as u64);
        }
        for _ in 0..2 {
            let (dec, granted) = evaluate_bucket_consume(
                RateLimitAlgorithm::TokenBucket,
                10,
                10,
                20,
                10_000,
                1,
                &mut st,
            );
            assert!(dec.allowed);
            assert!(dec.in_overdraft);
            assert_eq!(dec.remaining, 0);
            assert_eq!(granted, 1);
        }
        let (dec, granted) = evaluate_bucket_consume(
            RateLimitAlgorithm::TokenBucket,
            10,
            10,
            20,
            10_000,
            1,
            &mut st,
        );
        assert!(!dec.allowed);
        assert_eq!(granted, 0);
        assert_eq!(dec.retry_after_secs, 1);
    }

    #[test]
    fn test_sliding_window_rolls_previous_weight_monotonically() {
        let mut st = BucketAccountingState {
            last_ms: 5_000,
            epoch_sec: 5,
            ..Default::default()
        };
        for _ in 0..10 {
            let (d, _) = evaluate_bucket_consume(
                RateLimitAlgorithm::SlidingWindow,
                10,
                10,
                0,
                5_100,
                1,
                &mut st,
            );
            assert!(d.allowed);
        }
        for _ in 0..5 {
            let (d, _) = evaluate_bucket_consume(
                RateLimitAlgorithm::SlidingWindow,
                10,
                10,
                0,
                6_500,
                1,
                &mut st,
            );
            assert!(d.allowed);
        }
        let (blocked, _) = evaluate_bucket_consume(
            RateLimitAlgorithm::SlidingWindow,
            10,
            10,
            0,
            6_500,
            1,
            &mut st,
        );
        assert!(!blocked.allowed);
    }
}
