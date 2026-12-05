use std::fmt;
use std::time::Duration;

use crate::key::CompactPoolKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReuseMode {
    Exclusive,
    Sequential,
    Multiplexed,
}

impl fmt::Display for ReuseMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exclusive => write!(f, "Exclusive"),
            Self::Sequential => write!(f, "Sequential"),
            Self::Multiplexed => write!(f, "Multiplexed"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub key: CompactPoolKey,
    pub reuse_mode: ReuseMode,
    pub max_concurrent_streams: u32,
    pub idle_timeout: Duration,
    pub max_lifetime: Option<Duration>,
}

impl ConnectionProfile {
    #[inline]
    pub fn new(
        key: CompactPoolKey,
        reuse_mode: ReuseMode,
        idle_timeout: Duration,
        max_concurrent_streams: u32,
    ) -> Self {
        assert!(
            !idle_timeout.is_zero(),
            "ConnectionProfile idle_timeout must be > 0"
        );
        assert!(
            max_concurrent_streams > 0,
            "ConnectionProfile max_concurrent_streams must be > 0"
        );

        Self {
            key,
            reuse_mode,
            max_concurrent_streams,
            idle_timeout,
            max_lifetime: None,
        }
    }

    #[inline]
    pub fn exclusive(key: CompactPoolKey, idle_timeout: Duration) -> Self {
        Self::new(key, ReuseMode::Exclusive, idle_timeout, 1)
    }

    #[inline]
    pub fn sequential(key: CompactPoolKey, idle_timeout: Duration) -> Self {
        Self::new(key, ReuseMode::Sequential, idle_timeout, 1)
    }

    #[inline]
    pub fn multiplexed(
        key: CompactPoolKey,
        idle_timeout: Duration,
        max_concurrent_streams: u32,
    ) -> Self {
        Self::new(
            key,
            ReuseMode::Multiplexed,
            idle_timeout,
            max_concurrent_streams,
        )
    }

    #[inline]
    pub fn with_max_lifetime(mut self, lifetime: Option<Duration>) -> Self {
        self.max_lifetime = lifetime;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velda_core::lut::ip::v4_to_u128;

    #[test]
    fn constructors() {
        let key = CompactPoolKey::tcp(v4_to_u128(0x7F00_0001), 8080u16.to_be());
        let timeout = Duration::from_secs(30);

        let excl = ConnectionProfile::exclusive(key, timeout);
        assert_eq!(excl.reuse_mode, ReuseMode::Exclusive);
        assert_eq!(excl.max_concurrent_streams, 1);
        assert_eq!(excl.idle_timeout, timeout);

        let seq = ConnectionProfile::sequential(key, timeout);
        assert_eq!(seq.reuse_mode, ReuseMode::Sequential);
        assert_eq!(seq.max_concurrent_streams, 1);
        assert_eq!(seq.idle_timeout, timeout);

        let mux = ConnectionProfile::multiplexed(key, timeout, 100);
        assert_eq!(mux.reuse_mode, ReuseMode::Multiplexed);
        assert_eq!(mux.max_concurrent_streams, 100);
        assert_eq!(mux.idle_timeout, timeout);

        assert_eq!(ReuseMode::Exclusive.to_string(), "Exclusive");
        assert_eq!(ReuseMode::Sequential.to_string(), "Sequential");
        assert_eq!(ReuseMode::Multiplexed.to_string(), "Multiplexed");
    }

    #[test]
    #[should_panic(expected = "idle_timeout must be > 0")]
    fn zero_idle_timeout() {
        let key = CompactPoolKey::tcp(v4_to_u128(0x7F00_0001), 8080u16.to_be());
        ConnectionProfile::new(key, ReuseMode::Sequential, Duration::ZERO, 1);
    }

    #[test]
    #[should_panic(expected = "max_concurrent_streams must be > 0")]
    fn zero_max_streams() {
        let key = CompactPoolKey::tcp(v4_to_u128(0x7F00_0001), 8080u16.to_be());
        ConnectionProfile::new(key, ReuseMode::Multiplexed, Duration::from_secs(30), 0);
    }
}
