use thiserror::Error;

#[derive(Debug, Error)]
pub enum XdpError {
    #[error("XDP I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error(
        "XDP capability mismatch on interface '{interface}': required {required}, actual {actual} ({reason})"
    )]
    CapabilityMismatch {
        interface: String,
        required: String,
        actual: String,
        reason: &'static str,
    },

    #[error(
        "XDP permission denied for '{operation}': required capabilities '{required_caps}' ({reason})"
    )]
    PermissionDenied {
        operation: &'static str,
        required_caps: &'static str,
        reason: &'static str,
    },

    #[error("Network interface '{0}' not found")]
    InterfaceNotFound(String),

    #[error(
        "Driver '{driver}' of interface '{interface}' does not support XDP mode '{mode}' ({reason})"
    )]
    DriverNotSupported {
        interface: String,
        driver: String,
        mode: &'static str,
        reason: &'static str,
    },

    #[error("UMEM allocation or registration failed: {0}")]
    UmemAllocation(String),

    #[error("XDP ring buffer '{ring_name}' is full (capacity: {capacity})")]
    RingFull {
        ring_name: &'static str,
        capacity: u32,
    },

    #[error("XDP ring buffer '{ring_name}' is empty")]
    RingEmpty { ring_name: &'static str },

    #[error("XDP socket option '{option}' failed with errno {errno}: {details}")]
    SocketOption {
        option: &'static str,
        errno: i32,
        details: String,
    },

    #[error("eBPF program '{program}' failed to attach to interface '{interface}': {reason}")]
    BpfProgram {
        program: &'static str,
        interface: String,
        reason: String,
    },

    #[error("TCP state transition failed from {from} to {to}: {reason}")]
    StateTransition {
        from: &'static str,
        to: &'static str,
        reason: String,
    },

    #[error("Checksum verification failed for protocol {protocol}")]
    ChecksumMismatch { protocol: &'static str },

    #[error(
        "Packet truncated: length {len} bytes is below minimum required {min_expected} bytes for {protocol}"
    )]
    PacketTruncated {
        protocol: &'static str,
        len: usize,
        min_expected: usize,
    },

    #[error("Connection reset by peer: {0}")]
    ConnectionReset(String),

    #[error("XDP operation '{0}' timed out")]
    Timeout(&'static str),
}

pub type Result<T> = std::result::Result<T, XdpError>;
