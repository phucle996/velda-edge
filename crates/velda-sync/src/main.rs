use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::time::sleep;
use tracing::{debug, error, info, warn};
use tracing_subscriber::filter::EnvFilter;
use velda_sync::{
    ControlPlaneProvider, LocalFileProvider, PreSyncStage, Provider, SyncComposition, SyncOutcome,
};

fn init_logger() {
    let filter = env::var("VELDA_SYNC_LOG_LEVEL")
        .or_else(|_| env::var("RUST_LOG"))
        .unwrap_or_else(|_| "info".into());
    let env_filter = EnvFilter::try_new(filter).unwrap_or_else(|_| EnvFilter::new("info"));
    let format = env::var("VELDA_SYNC_LOG_FORMAT")
        .unwrap_or_else(|_| "compact".into())
        .to_lowercase();

    if format == "json" {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .json()
            .with_current_span(false)
            .with_target(true)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(env_filter)
            .compact()
            .with_target(false)
            .try_init();
    }
}

async fn run_reconcile_cycle(composition: &mut SyncComposition) {
    let cycle_start = Instant::now();
    match composition.reconcile().await {
        Ok(outcome) => {
            let elapsed = cycle_start.elapsed();
            match outcome {
                SyncOutcome::Updated { changed_domains } => {
                    info!(
                        domains = ?changed_domains,
                        duration_ms = elapsed.as_millis(),
                        "Published configuration delta update"
                    );
                }
                SyncOutcome::Unchanged => {
                    debug!(
                        duration_ms = elapsed.as_millis(),
                        "Reconcile completed (unchanged)"
                    );
                }
            }
        }
        Err(err) => {
            error!(
                error = %err,
                duration_ms = cycle_start.elapsed().as_millis(),
                "Reconcile error (safe fallback, LKG preserved)"
            );
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() > 1 {
        let first = args[1].as_str();
        if matches!(first, "-v" | "--version" | "version") {
            let prov = velda_core::Provenance::current();
            println!("{}", prov.banner("velda-sync"));
            return Ok(());
        }
        if matches!(first, "-h" | "--help" | "help") {
            println!(
                "velda-sync — Configuration Synchronizer & Reconciler Daemon\n\n\
                 USAGE:\n    velda-sync [OPTIONS]\n\n\
                 OPTIONS:\n    -v, --version, version    Print version and build provenance information\n    -h, --help, help          Print help information\n\n\
                 ENVIRONMENT:\n    VELDA_SYNC_MODE           Synchronization mode (standalone, control_plane)\n    VELDA_STORAGE_DIR         Storage directory for LKG configurations\n    VELDA_SOCKET_PATH         Unix domain socket path for notifications\n    VELDA_POLL_INTERVAL_MS    Reconciliation polling interval in ms\n"
            );
            return Ok(());
        }
    }

    let _ = velda_core::provenance::watermark();
    let prov = velda_core::Provenance::current();
    init_logger();

    let storage_dir = env::var("VELDA_STORAGE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/velda"));

    let socket_path = env::var("VELDA_SOCKET_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/run/velda/edge.sock"));

    let poll_interval_ms: u64 = env::var("VELDA_POLL_INTERVAL_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000);

    let poll_interval = Duration::from_millis(poll_interval_ms);

    let staging_dir = env::var("VELDA_STAGING_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| storage_dir.join("staging"));

    let mode_str = env::var("VELDA_SYNC_MODE").unwrap_or_else(|_| "standalone".into());
    let (provider, mode_desc) = match mode_str.to_lowercase().as_str() {
        "control_plane" => {
            let endpoint = env::var("VELDA_CONTROL_PLANE_ENDPOINT")
                .unwrap_or_else(|_| "https://localhost:8443/api/v1/sync/snapshot".into());
            let control_plane_timeout_ms: u64 = env::var("VELDA_CONTROL_PLANE_TIMEOUT_MS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(10_000);

            let mut control_plane = ControlPlaneProvider::new(endpoint.clone())
                .with_timeout(Duration::from_millis(control_plane_timeout_ms));

            if let Ok(token_file) = env::var("VELDA_SYNC_TOKEN_FILE")
                && !token_file.trim().is_empty()
            {
                let token = std::fs::read_to_string(token_file.trim())?;
                control_plane = control_plane.with_sync_token(token);
            } else if let Ok(token) = env::var("VELDA_SYNC_TOKEN") {
                control_plane = control_plane.with_sync_token(token);
            }

            if let (Ok(cert), Ok(key)) =
                (env::var("VELDA_CLIENT_CERT"), env::var("VELDA_CLIENT_KEY"))
            {
                let ca = env::var("VELDA_CA_CERT").unwrap_or_default();
                control_plane = control_plane.with_mtls(ca, cert, key);
            } else if let Ok(ca) = env::var("VELDA_CA_CERT") {
                control_plane = control_plane.with_tls(ca);
            }

            if matches!(
                env::var("VELDA_CONTROL_PLANE_INSECURE_SKIP_VERIFY")
                    .ok()
                    .as_deref(),
                Some("1" | "true" | "TRUE")
            ) {
                control_plane = control_plane.with_insecure_skip_verify(true);
            }

            let desc = format!(
                "ControlPlane HTTP/mTLS (endpoint: {endpoint}, timeout: {control_plane_timeout_ms}ms)"
            );
            (Provider::ControlPlane(control_plane), desc)
        }
        _ => {
            let config_dir = env::var("VELDA_CONFIG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/etc/velda/config"));
            let desc = format!("LocalFile (dir: {})", config_dir.display());
            (
                Provider::LocalFile(LocalFileProvider::new(config_dir)),
                desc,
            )
        }
    };

    info!(
        version = prov.version,
        git_hash = prov.git_hash,
        author = prov.author,
        mode = %mode_desc,
        storage = %storage_dir.display(),
        socket = %socket_path.display(),
        interval_ms = poll_interval_ms,
        "Starting velda-sync daemon"
    );

    let stage = PreSyncStage::new(provider, staging_dir);
    let mut composition = SyncComposition::with_stage(stage, storage_dir, socket_path);

    let initial_start = Instant::now();
    match composition.reconcile().await {
        Ok(outcome) => {
            let elapsed = initial_start.elapsed();
            match outcome {
                SyncOutcome::Updated { changed_domains } => {
                    info!(
                        domains = ?changed_domains,
                        duration_ms = elapsed.as_millis(),
                        "Initial publication successful"
                    );
                }
                SyncOutcome::Unchanged => {
                    info!("Initial state up to date (no changes)");
                }
            }
        }
        Err(err) => {
            warn!(error = %err, "Initial sync warning (keeping existing LKG)");
        }
    }

    #[cfg(unix)]
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    info!("Running reconciliation loop. Waiting for signals...");

    loop {
        #[cfg(unix)]
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Received SIGINT (Ctrl+C). Initiating graceful shutdown...");
                break;
            }
            _ = sigterm.recv() => {
                info!("Received SIGTERM. Initiating graceful shutdown...");
                break;
            }
            _ = sleep(poll_interval) => {
                run_reconcile_cycle(&mut composition).await;
            }
        }

        #[cfg(not(unix))]
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Received Ctrl+C. Initiating graceful shutdown...");
                break;
            }
            _ = sleep(poll_interval) => {
                run_reconcile_cycle(&mut composition).await;
            }
        }
    }

    info!("Daemon stopped cleanly.");
    Ok(())
}
