use thiserror::Error;

#[derive(Debug, Error)]
pub enum RdmaError {
    #[error("RDMA I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("RDMA library / FFI error: {0}")]
    Library(String),

    #[error("Verbs hardware error: {0} (errno: {1})")]
    Verbs(String, i32),

    #[error("RDMA device '{0}' not found")]
    DeviceNotFound(String),

    #[error("QP state transition failed from {from} to {to}: {reason}")]
    StateTransition {
        from: &'static str,
        to: &'static str,
        reason: String,
    },

    #[error("RDMA Receiver Not Ready (RNR) exhausted")]
    RnrExhausted,

    #[error(
        "Insufficient RDMA flow control credits (available: {available}, required: {required})"
    )]
    InsufficientCredits { available: u32, required: u32 },

    #[error("RDMA slab arena exhausted for class {class:?}")]
    ArenaExhausted { class: &'static str },

    #[error("RDMA operation timed out: {0}")]
    Timeout(String),

    #[error("RDMA connection closed: {0}")]
    Disconnected(String),

    #[error("RDMA buffer too small (capacity: {capacity}, needed: {needed})")]
    BufferTooSmall { capacity: usize, needed: usize },

    #[error("RDMA invalid configuration: {0}")]
    Config(String),

    #[error("RDMA mock error: {0}")]
    Mock(String),
}

impl RdmaError {
    #[cold]
    #[inline(never)]
    pub fn wc_failed(status: u32) -> Self {
        Self::Verbs(
            format!("Work completion failed with status {}", status),
            status as i32,
        )
    }
}
