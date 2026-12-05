use std::env;
pub use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::EnvFilter;

pub fn init_logger() -> Option<WorkerGuard> {
    let filter = env::var("VELDA_SYNC_LOG_LEVEL")
        .or_else(|_| env::var("RUST_LOG"))
        .unwrap_or_else(|_| "info".into());

    let env_filter = EnvFilter::try_new(filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let format = env::var("VELDA_SYNC_LOG_FORMAT")
        .unwrap_or_else(|_| "compact".into())
        .to_lowercase();

    let (non_blocking, guard) = tracing_appender::non_blocking(std::io::stdout());

    let init_result = if format == "json" {
        tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .json()
            .with_current_span(false)
            .with_target(true)
            .with_writer(non_blocking)
            .try_init()
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .compact()
            .with_target(false)
            .with_writer(non_blocking)
            .try_init()
    };

    if init_result.is_ok() {
        Some(guard)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_idempotent() {
        let _g1 = init_logger();
        let _g2 = init_logger();
    }
}
