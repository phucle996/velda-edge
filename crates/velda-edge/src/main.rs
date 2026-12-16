use tokio::sync::watch;
use velda_edge::{EdgeConfig, EdgeSupervisor, HardwareTopology, resolve_runtime_profile};

#[cfg(all(
    feature = "jemalloc",
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(all(
    feature = "jemalloc",
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
// SAFETY: jemalloc reads the null-terminated malloc_conf C string symbol at process startup.
#[unsafe(export_name = "malloc_conf")]
pub static MALLOC_CONF: &[u8] =
    b"background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:1000,percpu_arena:percpu,abort_conf:true\0";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let first_arg = std::env::args().nth(1);
    if matches!(first_arg.as_deref(), Some("keygen")) {
        return run_keygen_cli();
    }
    if matches!(first_arg.as_deref(), Some("-h" | "--help" | "help")) {
        println!(
            "Velda Edge — High-Performance Edge Traffic Engine\n\n\
             USAGE:\n    velda-edge [OPTIONS|SUBCOMMAND]\n\n\
             SUBCOMMANDS:\n    keygen [--out <dir>] [--force]    Generate X25519 dp-seal.pub, dp-seal.key, and cp-local.key\n\n\
             OPTIONS:\n    -v, --version, version    Print version and build provenance information\n    -h, --help, help          Print help information\n\n\
             ENVIRONMENT:\n    VELDA_STORAGE_DIR             Storage directory containing compiled runtime/ and artifacts/\n    VELDA_SOCKET_PATH             Unix domain socket path for velda-sync IPC notifications\n    VELDA_DP_SEAL_KEY_FILE        Path to X25519 PKCS#8 private key PEM for RAM unsealing\n    VELDA_DP_SEAL_KEY_PREV_FILES  Comma-separated paths to previous X25519 private key PEMs for rotation\n"
        );
        return Ok(());
    }

    let _ = velda_core::provenance::watermark();
    let prov = velda_core::Provenance::current();
    let config = EdgeConfig::default();
    let hardware = HardwareTopology::probe();
    let runtime_profile = resolve_runtime_profile(&config.runtime_dir(), &hardware);
    let worker_threads = runtime_profile.transport.io_workers.max(1);
    let cpu_pinning = runtime_profile.transport.cpu_pinning;

    let listeners = match velda_edge::app::config::load_listeners(&config.runtime_dir()) {
        Ok(list) => list
            .iter()
            .map(|l| {
                let tls_suffix = if l.tls.enabled { "+TLS" } else { "" };
                format!(
                    "{} ({}{})",
                    l.address,
                    l.application.protocol.to_uppercase(),
                    tls_suffix
                )
            })
            .collect::<Vec<_>>(),
        Err(_) => Vec::new(),
    };

    velda_edge::print_startup_banner(
        &prov,
        &hardware,
        worker_threads,
        cpu_pinning,
        &config.runtime_dir(),
        &listeners,
    );

    if matches!(first_arg.as_deref(), Some("-v" | "--version" | "version")) {
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .compact()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Some(rmem) = hardware.kernel.rmem_max {
        const RECOMMENDED_BUFFER: u64 = 2 * 1024 * 1024;
        if rmem < RECOMMENDED_BUFFER {
            let rmem_kb = rmem / 1024;
            tracing::warn!(
                rmem_max = rmem,
                rmem_kb,
                recommended = 16_777_216,
                "Kernel UDP buffer (rmem_max) is low ({}KB). For high-throughput HTTP/3, recommended: net.core.rmem_max=16777216",
                rmem_kb
            );
        }
    }

    #[cfg(unix)]
    auto_elevate_nofile_limit();
    #[cfg(unix)]
    auto_elevate_memlock_limit();

    tracing::info!(
        cores = hardware.available_cores,
        workers = worker_threads,
        cpu_pinning,
        "Bootstrapping Thread-Per-Core (Share-Nothing / Core-Affined) Edge Architecture"
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_name("velda-supervisor")
        .build()?;

    runtime.block_on(async_main(config))
}

async fn async_main(config: EdgeConfig) -> Result<(), Box<dyn std::error::Error>> {
    let supervisor = EdgeSupervisor::bootstrap(config)?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        let ctrl_c = async {
            let _ = tokio::signal::ctrl_c().await;
        };

        #[cfg(unix)]
        let terminate = async {
            if let Ok(mut sig) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                sig.recv().await;
            }
        };

        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();

        tokio::select! {
            _ = ctrl_c => tracing::info!("Received SIGINT (Ctrl+C); initiating graceful edge shutdown..."),
            _ = terminate => tracing::info!("Received SIGTERM; initiating graceful edge shutdown..."),
        }

        let _ = shutdown_tx.send(true);

        let _ = tokio::signal::ctrl_c().await;
        tracing::warn!("Received second interrupt signal; forcing immediate exit");
        std::process::exit(1);
    });

    supervisor.run(shutdown_rx).await?;
    tracing::info!("Velda Edge Data Plane stopped cleanly.");
    Ok(())
}

#[cfg(unix)]
fn auto_elevate_nofile_limit() {
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: rlim is a valid initialized rlimit struct passed to POSIX getrlimit.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } != 0 {
        return;
    }

    const DESIRED_LIMIT: libc::rlim_t = 1_048_576;
    let initial_cur = rlim.rlim_cur;
    let initial_max = rlim.rlim_max;

    rlim.rlim_cur = DESIRED_LIMIT;
    rlim.rlim_max = DESIRED_LIMIT.max(initial_max);
    // SAFETY: rlim holds valid RLIMIT_NOFILE bounds for POSIX setrlimit.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rlim) } == 0 {
        tracing::info!(
            from_cur = initial_cur,
            to_cur = rlim.rlim_cur,
            from_max = initial_max,
            to_max = rlim.rlim_max,
            "Elevated file descriptor limit (RLIMIT_NOFILE) to datacenter scale"
        );
        return;
    }

    rlim.rlim_cur = initial_max;
    rlim.rlim_max = initial_max;
    // SAFETY: rlim holds the kernel-reported hard limit for POSIX setrlimit.
    if rlim.rlim_cur > initial_cur && unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rlim) } == 0 {
        tracing::info!(
            from_cur = initial_cur,
            to_cur = rlim.rlim_cur,
            max = initial_max,
            "Elevated soft file descriptor limit to hard limit (RLIMIT_NOFILE)"
        );
    }
}

#[cfg(unix)]
fn auto_elevate_memlock_limit() {
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: rlim is a valid initialized rlimit struct passed to POSIX getrlimit.
    if unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut rlim) } != 0 {
        return;
    }

    let initial_cur = rlim.rlim_cur;
    let initial_max = rlim.rlim_max;

    rlim.rlim_cur = libc::RLIM_INFINITY;
    rlim.rlim_max = libc::RLIM_INFINITY;
    // SAFETY: rlim holds RLIM_INFINITY bounds for POSIX setrlimit.
    if unsafe { libc::setrlimit(libc::RLIMIT_MEMLOCK, &rlim) } == 0 {
        tracing::info!(
            from_cur = initial_cur,
            "Elevated locked memory limit (RLIMIT_MEMLOCK) to unlimited for hardware RDMA pinning"
        );
        return;
    }

    rlim.rlim_cur = initial_max;
    rlim.rlim_max = initial_max;
    // SAFETY: rlim holds the kernel-reported hard limit for POSIX setrlimit.
    if rlim.rlim_cur > initial_cur && unsafe { libc::setrlimit(libc::RLIMIT_MEMLOCK, &rlim) } == 0 {
        tracing::info!(
            from_cur = initial_cur,
            to_cur = rlim.rlim_cur,
            max = initial_max,
            "Elevated soft locked memory limit to hard limit (RLIMIT_MEMLOCK)"
        );
    }
}

fn run_keygen_cli() -> Result<(), Box<dyn std::error::Error>> {
    let mut out_dir = std::path::PathBuf::from(".");
    let mut force = false;
    let mut args = std::env::args().skip(2);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" | "-o" => {
                let val = args
                    .next()
                    .ok_or("missing directory argument after --out")?;
                out_dir = std::path::PathBuf::from(val);
            }
            "--force" | "-f" => force = true,
            other => return Err(format!("unknown keygen flag: {other}").into()),
        }
    }

    std::fs::create_dir_all(&out_dir)?;
    let pub_path = out_dir.join("dp-seal.pub");
    let priv_path = out_dir.join("dp-seal.key");
    let local_path = out_dir.join("cp-local.key");

    if !force {
        for p in [&pub_path, &priv_path, &local_path] {
            if p.exists() {
                return Err(format!(
                    "refusing to overwrite existing key file {} (pass --force to replace)",
                    p.display()
                )
                .into());
            }
        }
    }

    let kp = velda_seal::generate_keypair_pem()?;
    let local_key = velda_seal::generate_local_key_hex()?;

    write_key_file(&pub_path, kp.public_pem.as_bytes(), 0o644)?;
    write_key_file(&priv_path, kp.private_pem.as_bytes(), 0o400)?;
    write_key_file(&local_path, format!("{local_key}\n").as_bytes(), 0o400)?;

    println!(
        "Generated Velda 3-key set (dp key_id={}):\n  {} (0644 -> Control Plane VELDA_DP_SEAL_PUB_FILE)\n  {} (0400 -> Data Plane VELDA_DP_SEAL_KEY_FILE)\n  {} (0400 -> Control Plane VELDA_CP_LOCAL_KEY_FILE)",
        kp.key_id_hex,
        pub_path.display(),
        priv_path.display(),
        local_path.display()
    );
    Ok(())
}

fn write_key_file(path: &std::path::Path, content: &[u8], mode: u32) -> std::io::Result<()> {
    if path.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::remove_file(path)?;
    }
    std::fs::write(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    let _ = mode;
    Ok(())
}
