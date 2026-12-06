use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const FLAG_LIVE: u8 = 1 << 0;
const FLAG_READY: u8 = 1 << 1;
const FLAG_DRAINING: u8 = 1 << 2;

#[derive(Debug, Clone)]
pub struct HealthState {
    bits: Arc<AtomicU8>,
}

impl Default for HealthState {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthState {
    pub fn new() -> Self {
        Self {
            bits: Arc::new(AtomicU8::new(FLAG_LIVE)),
        }
    }

    #[inline]
    fn set_flag(&self, flag: u8, on: bool) {
        if on {
            self.bits.fetch_or(flag, Ordering::Release);
        } else {
            self.bits.fetch_and(!flag, Ordering::Release);
        }
    }

    #[inline]
    pub fn set_ready(&self, ready: bool) {
        self.set_flag(FLAG_READY, ready);
    }

    #[inline]
    pub fn set_live(&self, live: bool) {
        self.set_flag(FLAG_LIVE, live);
    }

    #[inline]
    pub fn set_draining(&self, draining: bool) {
        self.set_flag(FLAG_DRAINING, draining);
    }

    #[inline(always)]
    pub fn bits(&self) -> u8 {
        self.bits.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_live(&self) -> bool {
        self.bits() & FLAG_LIVE != 0
    }

    #[inline]
    pub fn is_ready(&self) -> bool {
        self.bits() & FLAG_READY != 0
    }

    #[inline]
    pub fn is_draining(&self) -> bool {
        self.bits() & FLAG_DRAINING != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_state_flags() {
        let state = HealthState::new();
        let alias = state.clone();
        assert!(state.is_live() && !state.is_ready() && !state.is_draining());

        alias.set_ready(true);
        alias.set_draining(true);
        assert_eq!(state.bits(), 0b111);

        state.set_ready(false);
        state.set_live(false);
        assert!(!alias.is_live() && !alias.is_ready() && alias.is_draining());
        assert_eq!(alias.bits(), 0b100);
    }
}
