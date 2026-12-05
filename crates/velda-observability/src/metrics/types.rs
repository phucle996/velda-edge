pub use velda_core::lut::{InternalStatus, PipeKind, WireProtocol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamCompletion {
    pub internal_status: InternalStatus,
    pub bytes_rx: u64,
    pub bytes_tx: u64,
    pub duration_ns: u64,
    pub ttfb_ns: u64,
}

const _: () = assert!(std::mem::size_of::<StreamCompletion>() == 40);

impl StreamCompletion {
    #[inline(always)]
    pub const fn new(
        internal_status: InternalStatus,
        bytes_rx: u64,
        bytes_tx: u64,
        duration_ns: u64,
        ttfb_ns: u64,
    ) -> Self {
        Self {
            internal_status,
            bytes_rx,
            bytes_tx,
            duration_ns,
            ttfb_ns,
        }
    }
}
