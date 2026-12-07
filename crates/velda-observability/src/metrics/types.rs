pub use velda_core::lut::{PipeKind, Reason, WireProtocol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamCompletion {
    pub reason: Reason,
    pub bytes_rx: u64,
    pub bytes_tx: u64,
    pub duration_ns: u64,
    pub ttfb_ns: u64,
}

const _: () = assert!(std::mem::size_of::<StreamCompletion>() == 40);

impl StreamCompletion {
    #[inline(always)]
    pub const fn new(
        reason: Reason,
        bytes_rx: u64,
        bytes_tx: u64,
        duration_ns: u64,
        ttfb_ns: u64,
    ) -> Self {
        Self {
            reason,
            bytes_rx,
            bytes_tx,
            duration_ns,
            ttfb_ns,
        }
    }
}
