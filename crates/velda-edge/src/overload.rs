//! Control-plane resource overload sampling and saturation monitoring (`velda_edge::overload`).
//!
//! ```text
//!   velda-supervisor (SCHED_OTHER)
//!     └─► run_overload_monitor(tracker, 1s, shutdown)
//!           └─► tracker.sample_and_update() ──► atomic hysteresis read by traffic hot paths
//! ```
//!
//! Executes on `velda-supervisor` (`SCHED_OTHER`) so critical OOM/DDoS memory shedding state
//! updates reliably even when Data Plane traffic cores saturate CPU and starve `SCHED_IDLE`.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use velda_core::hardware::OverloadTracker;

/// Default sampling interval for resource overload monitoring (1000 ms / 1 second).
pub const DEFAULT_OVERLOAD_SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);

/// Asynchronous loop sampling host/container memory saturation and updating [`OverloadTracker`].
pub async fn run_overload_monitor(
    tracker: Arc<OverloadTracker>,
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            res = shutdown.changed() => {
                if res.is_err() || *shutdown.borrow() {
                    tracing::debug!("Overload monitor task stopping on shutdown signal");
                    break;
                }
            }
            _ = ticker.tick() => {
                let level = tracker.sample_and_update();
                if level.is_critical() {
                    tracing::warn!(
                        level = ?level,
                        current_bytes = tracker.current_memory_bytes(),
                        limit_bytes = tracker.total_memory_bytes(),
                        "CRITICAL memory overload detected: shedding connections and shedding load"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::watch;
    use velda_core::hardware::OverloadConfig;

    #[tokio::test]
    async fn test_overload_monitor_shutdown() {
        let config = OverloadConfig::default();
        let tracker = Arc::new(OverloadTracker::new(config, 1_000_000_000));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let handle = tokio::spawn(run_overload_monitor(
            tracker,
            Duration::from_millis(10),
            shutdown_rx,
        ));

        tokio::time::sleep(Duration::from_millis(25)).await;
        shutdown_tx.send(true).unwrap();

        tokio::time::timeout(Duration::from_millis(100), handle)
            .await
            .expect("Overload monitor task must terminate cleanly upon shutdown signal")
            .unwrap();
    }
}
