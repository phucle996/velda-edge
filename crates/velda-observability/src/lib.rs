pub(crate) mod worker_tls {
    use std::cell::Cell;

    pub(crate) struct WorkerTls {
        pub(crate) weyl: Cell<u64>,
    }

    impl WorkerTls {
        const fn new() -> Self {
            Self { weyl: Cell::new(0) }
        }
    }

    thread_local! {
        pub(crate) static WORKER_TLS: WorkerTls = const { WorkerTls::new() };
    }
}

pub mod container_log;
pub mod metrics;
pub mod sampling;
pub mod telemetry;

pub use container_log::*;
pub use metrics::*;
pub use telemetry::*;
