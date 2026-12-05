pub mod control_plane;
pub mod local_file;
pub mod logger;
pub mod metrics;

pub use control_plane::ControlPlaneProvider;
pub use local_file::LocalFileProvider;
pub use logger::{WorkerGuard, init_logger};
pub use metrics::{MetricsSnapshot, SyncMetrics};

#[derive(Debug, Clone)]
pub enum Provider {
    LocalFile(LocalFileProvider),
    ControlPlane(ControlPlaneProvider),
}
