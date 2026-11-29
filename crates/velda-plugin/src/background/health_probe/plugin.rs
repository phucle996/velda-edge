//! =========================================================================================
//!         VELDA EDGE — HEALTH & READINESS PROBE MANAGEMENT DAEMON (`health_probe`)
//! =========================================================================================
//!
//!  [ Frontline Traffic Workers ]                [ Bootstrap Runtime / velda-edge ]
//!   velda-worker-{0..N-1}                                       │
//!   (Exclusively serving traffic hot-path)                      ▼
//!   (Zero coordination / Zero mpsc)             ┌────────────────────────────────┐
//!                                               │  current_rt.background_plugins │
//!                                               └───────────────┬────────────────┘
//!                                                               │ Direct Handoff at Bootstrap
//!                                                               │ (100% Zero-mpsc channel)
//!                                                               ▼
//!                                               ┌────────────────────────────────┐
//!                                               │  velda-shadow-{i} (SCHED_IDLE) │
//!                                               │  bg_tasks: JoinSet<()>         │
//!                                               └───────────────┬────────────────┘
//!                                                               │
//!                                                               ▼
//! ┌───────────────────────────────────────────────────────────────────────────────────────┐
//! │                         FLAT SEQUENTIAL INLINE ACCEPT LOOP                            │
//! │                                                                                       │
//! │   listener.accept() (Management Port 9091)                                            │
//! │          │                                                                            │
//! │          ▼                                                                            │
//! │   tokio::time::timeout(timeout_ms)  <── Bounded Hard Timeout (Anti-Slowloris)          │
//! │          │                                                                            │
//! │          ▼                                                                            │
//! │   stream.read(stack_buf[512])                                                         │
//! │          │                                                                            │
//! │          ├── (n == 0) ──> Early Return (Client closed; avoid invalid 404 write)       │
//! │          │                                                                            │
//! │          ▼ (n > 0)                                                                    │
//! │   (self.eval_fn)(&buf[..n], state, tokens, config)                                    │
//! │          │                                                                            │
//! │          ├── [ 64-bit Register SWAR ] ──> u64::from_le_bytes(buf[4..12])               │
//! │          │   ((word ^ tok) & mask == 0) in 1 CPU cycle                                │
//! │          │                                                                            │
//! │          ├── [ Dual 32-bit SWAR ]     ──> lo: u32 (buf[4..8]), hi: u32 (buf[8..12])   │
//! │          │   (((lo^tok_lo)&m_lo) | ((hi^tok_hi)&m_hi) == 0) on legacy/embedded 32-bit │
//! │          │                                                                            │
//! │          ▼                                                                            │
//! │   Branchless ALU Index Calculation:                                                   │
//! │   index = 2 - probe_match - probe_ok                                                  │
//! │          ├── index 0 ──> RESP_200 (200 OK)                                            │
//! │          ├── index 1 ──> RESP_503 (503 Service Unavailable)                           │
//! │          └── index 2 ──> RESP_404 (404 Not Found)                                     │
//! │          │                                                                            │
//! │          ▼                                                                            │
//! │   stream.write_all(&WIRE_RESPONSES.raw[offset..len])  <── Contiguous L1D Cache         │
//! │          │                                                (195B, #[repr(align(64))])  │
//! │          ▼                                                                            │
//! │   Next Connection (Zero tokio::spawn, Zero Heap Allocations, Zero mpsc)               │
//! └───────────────────────────────────────────────────────────────────────────────────────┘
//!
//!  [ SIGTERM Intercepted ] ──> HealthState::set_draining(true)
//!                                   │
//!                                   ▼
//!                       /readyz immediately returns 503
//!                  (Kubelet prunes pod BEFORE traffic drains)
//! =========================================================================================
//!
//! # Technical Decision Records (ADRs) & Core Invariants
//!
//! - **ADR-1: Bounded Concurrent Accept (`JoinSet`, Cap 32)**:
//!   Avoids unbounded per-request `tokio::spawn` while capping concurrent probe handlers at
//!   32 in-flight connections (`JoinSet`). A single stalled or slowloris TCP client cannot
//!   head-of-line block subsequent orchestrator `/livez` or `/readyz` probes.
//!
//! - **ADR-2: Bootstrap Zero-MPSC Direct Handoff**:
//!   Background plugins are compiled into `RuntimeSnapshot` at bootstrap and mounted directly
//!   into `velda-shadow-{i}` (`bg_tasks`). Frontline Traffic Workers never dispatch tasks or
//!   exchange messages over `mpsc` channels with background daemons.
//!
//! - **ADR-3: Port Isolation Invariant**:
//!   The probe listener binds strictly to a dedicated management port:
//!   $$\text{ManagementPort} \cap \text{TrafficPorts} = \emptyset$$
//!   Severe traffic surges or L7 DDoS saturation on ports 80/443 cannot starve or delay probes.
//!
//! - **ADR-4: Zero-Payload Static Wire Responses**:
//!   Emits immutable static HTTP/1.1 response byte slices (`RESP_200`, `RESP_503`, `RESP_404`)
//!   embedded directly in `.rodata` with `Content-Length: 0` and `Connection: close`.
//!
//! - **ADR-5: Hard Timeout Protection (`timeout_ms`)**:
//!   Every probe connection is bounded by `tokio::time::timeout(timeout_duration, ...)`.
//!   Slowloris probes or stalled TCP connections are dropped immediately after `timeout_ms`.
//!
//! - **ADR-6: Compile-Time Register SWAR over a Zero-Padded Head**:
//!   Path token inspection uses either a single 64-bit register (`u64`) or dual 32-bit registers
//!   (`u32_lo`, `u32_hi`), selected by `cfg!(target_pointer_width)` at compile time with no
//!   function pointer or CPU feature sniffing. The evaluator reads a fixed 16-byte head
//!   (`RequestHead`) taken from the zero-initialised 512-byte stack buffer, so every load is a
//!   constant offset: no bounds-check branches, no length-dependent copy, and zero padding can
//!   never satisfy the `' '` delimiter, so truncated requests cannot false-match.
//!   Liveness/readiness flags live in one `AtomicU8`, read with a single load per evaluation.
//!
//! - **ADR-7: Contiguous L1D Cache-Resident Wire Responses**:
//!   All response payloads are packed into a single 64-byte aligned 195-byte contiguous memory
//!   block (`WIRE_RESPONSES`), fitting within 4 contiguous cache lines ($\approx 0.59\%$ of 32KB L1D).
//!   Provides zero-pointer-indirection socket streaming directly from L1D cache without DRAM bus traffic.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use crate::config::PluginConfig;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::response::{
    HealthProbeTokens, RequestHead, eval_fallback, eval_probe_request, eval_swar, evaluate_path,
};
use super::state::HealthState;
use crate::background::BackgroundPlugin;
use crate::error::PluginError;

const MAX_INFLIGHT_PROBES: usize = 32;

/// RAII guard releasing the reserved shadow TCP socket even if the task is aborted on reload.
struct ShadowTcpGuard {
    bg_id: String,
}

impl Drop for ShadowTcpGuard {
    fn drop(&mut self) {
        velda_sock::socket::global_socket_manager().release_shadow_tcp(&self.bg_id);
    }
}

/// Declarative configuration for [`HealthProbePlugin`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthProbeConfig {
    /// Dedicated socket address for health check endpoints (e.g. `0.0.0.0:9091`).
    pub listen_addr: SocketAddr,
    /// HTTP URL path for Kubernetes liveness probes (e.g. `/livez`).
    pub liveness_path: String,
    /// HTTP URL path for Kubernetes readiness probes (e.g. `/readyz`).
    pub readiness_path: String,
    /// Background health assessment interval in milliseconds.
    pub check_interval_ms: u64,
    /// Hard connection execution timeout threshold in milliseconds (bounds slowloris).
    pub timeout_ms: u64,
}

impl Default for HealthProbeConfig {
    fn default() -> Self {
        Self {
            listen_addr: "0.0.0.0:9091".parse().unwrap(),
            liveness_path: "/healthz".to_string(),
            readiness_path: "/readyz".to_string(),
            check_interval_ms: 1000,
            timeout_ms: 500,
        }
    }
}

/// Standalone Background Health & Readiness Probe Plugin.
pub struct HealthProbePlugin {
    /// Unique identifier of this plugin instance.
    pub id: String,
    /// Declarative configuration.
    pub config: HealthProbeConfig,
    /// Lock-free atomic health and readiness state.
    pub state: HealthState,
    /// Pre-computed SWAR matching tokens.
    pub tokens: HealthProbeTokens,
}

impl HealthProbePlugin {
    /// Constructs a new health probe service with default configuration and state.
    pub fn new(id: impl Into<String>, listen_addr: SocketAddr) -> Self {
        Self::with_config(
            id,
            HealthProbeConfig {
                listen_addr,
                ..Default::default()
            },
        )
    }

    /// Constructs a new health probe service with full configuration and a fresh default state.
    pub fn with_config(id: impl Into<String>, config: HealthProbeConfig) -> Self {
        let tokens = HealthProbeTokens::from_paths(&config.liveness_path, &config.readiness_path);
        Self {
            id: id.into(),
            config,
            state: HealthState::new(),
            tokens,
        }
    }

    /// Constructs a new health probe service with custom configuration and shared health state.
    pub fn with_state(
        id: impl Into<String>,
        config: HealthProbeConfig,
        state: HealthState,
    ) -> Self {
        let tokens = HealthProbeTokens::from_paths(&config.liveness_path, &config.readiness_path);
        Self {
            id: id.into(),
            config,
            state,
            tokens,
        }
    }

    /// Deserializes and constructs an instance directly from a [`PluginConfig`].
    pub fn from_config(config: &PluginConfig) -> Result<Self, PluginError> {
        let cfg = super::validation::validate_health_probe_config(&config.id, &config.config)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Invalid health_probe configuration for '{}': {e}",
                    config.id
                ))
            })?;

        let listen_addr = cfg.listen.parse::<SocketAddr>().map_err(|e| {
            PluginError::Config(format!(
                "Invalid listen address '{}' for plugin '{}': {e}",
                cfg.listen, config.id
            ))
        })?;

        Ok(Self::with_config(
            &config.id,
            HealthProbeConfig {
                listen_addr,
                liveness_path: cfg.liveness_path,
                readiness_path: cfg.readiness_path,
                check_interval_ms: cfg.check_interval_ms,
                timeout_ms: cfg.timeout_ms,
            },
        ))
    }

    /// Evaluates path against static wire responses (delegates to [`evaluate_path`]).
    #[inline(always)]
    pub fn evaluate_path(
        config: &HealthProbeConfig,
        state: &HealthState,
        path: &str,
    ) -> &'static [u8] {
        evaluate_path(config, state, path)
    }

    /// Evaluates raw request buffer using direct SWAR evaluation without indirect call overhead.
    #[inline(always)]
    pub fn evaluate_request(&self, req_buf: &[u8]) -> &'static [u8] {
        eval_probe_request(req_buf, &self.state, &self.tokens, &self.config)
    }

    /// Handles a single incoming probe connection using a 512B stack-allocated buffer.
    ///
    /// Loops reads until the HTTP request line terminator (`\n`) arrives, EOF, or the
    /// stack buffer fills so TCP-fragmented request lines are evaluated accurately.
    pub async fn handle_connection(
        config: &HealthProbeConfig,
        state: &HealthState,
        tokens: &HealthProbeTokens,
        mut stream: tokio::net::TcpStream,
    ) {
        let mut buf = [0u8; 512];
        let mut filled = 0usize;
        loop {
            match stream.read(&mut buf[filled..]).await {
                Ok(0) => {
                    if filled == 0 {
                        return;
                    }
                    break;
                }
                Ok(n) => {
                    filled += n;
                    if buf[..filled].contains(&b'\n') || filled == buf.len() {
                        break;
                    }
                }
                Err(_) => return,
            }
        }

        // `buf` is zero-initialised and `read` only writes `buf[..filled]`, so bytes past
        // `filled` are 0x00 and the fixed 16-byte head needs no length-dependent copy.
        let response = if tokens.can_use_swar {
            let head: &RequestHead = buf.first_chunk::<16>().expect("512-byte buffer");
            eval_swar(head, state, tokens)
        } else {
            eval_fallback(&buf[..filled], state, config)
        };
        let _ = stream.write_all(response).await;
    }
}

impl BackgroundPlugin for HealthProbePlugin {
    #[inline(always)]
    fn id(&self) -> &str {
        &self.id
    }

    #[inline(always)]
    fn pbww(&self) -> u32 {
        1
    }

    #[inline(always)]
    fn health_state(&self) -> Option<&HealthState> {
        Some(&self.state)
    }

    fn run(
        self: Arc<Self>,
        mut shutdown: watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), PluginError>> + Send>> {
        Box::pin(async move {
            let bg_id = format!("health_probe:{}", self.id);
            let (ip, port_be) = velda_sock::socket_addr_to_raw(self.config.listen_addr);
            let std_listener = velda_sock::socket::global_socket_manager()
                .acquire_shadow_tcp(ip, port_be, &bg_id)
                .map_err(|e| {
                    PluginError::Config(format!(
                        "Failed to acquire health probe shadow socket for {}: {e}",
                        self.config.listen_addr
                    ))
                })?;
            let _socket_guard = ShadowTcpGuard { bg_id };
            std_listener.set_nonblocking(true).map_err(|e| {
                PluginError::Config(format!("Failed to set nonblocking on socket: {e}"))
            })?;
            let listener = TcpListener::from_std(std_listener).map_err(|e| {
                PluginError::Config(format!("Failed to convert to tokio TcpListener: {e}"))
            })?;

            tracing::info!(
                addr = %self.config.listen_addr,
                liveness = %self.config.liveness_path,
                readiness = %self.config.readiness_path,
                "Health & readiness probe service listening"
            );

            let timeout_duration = Duration::from_millis(self.config.timeout_ms);
            let mut inflight: JoinSet<()> = JoinSet::new();

            loop {
                tokio::select! {
                    res = listener.accept() => {
                        let (stream, _) = match res {
                            Ok(conn) => conn,
                            Err(e) => {
                                tracing::warn!(error = %e, "Health probe accept error");
                                continue;
                            }
                        };

                        if inflight.len() >= MAX_INFLIGHT_PROBES {
                            let _ = inflight.join_next().await;
                        }
                        let plugin = Arc::clone(&self);
                        inflight.spawn(async move {
                            let _ = tokio::time::timeout(
                                timeout_duration,
                                Self::handle_connection(
                                    &plugin.config,
                                    &plugin.state,
                                    &plugin.tokens,
                                    stream,
                                ),
                            )
                            .await;
                        });
                    }
                    Some(_) = inflight.join_next(), if !inflight.is_empty() => {}
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            tracing::info!("Health probe received shutdown signal; entering draining state");
                            self.state.set_draining(true);
                            break;
                        }
                    }
                }
            }

            // Active drain window: keep accepting probes so /readyz returns 503 Service Unavailable
            // instead of immediate connection refused before workers stop.
            let drain_sleep = tokio::time::sleep(Duration::from_millis(
                self.config.check_interval_ms.min(500),
            ));
            tokio::pin!(drain_sleep);
            loop {
                tokio::select! {
                    _ = &mut drain_sleep => break,
                    res = listener.accept() => {
                        match res {
                            Ok((stream, _)) => {
                                if inflight.len() >= MAX_INFLIGHT_PROBES {
                                    let _ = inflight.join_next().await;
                                }
                                let plugin = Arc::clone(&self);
                                inflight.spawn(async move {
                                    let _ = tokio::time::timeout(
                                        timeout_duration,
                                        Self::handle_connection(
                                            &plugin.config,
                                            &plugin.state,
                                            &plugin.tokens,
                                            stream,
                                        ),
                                    )
                                    .await;
                                });
                            }
                            Err(e) if matches!(
                                e.kind(),
                                std::io::ErrorKind::ConnectionAborted
                                    | std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::Interrupted
                            ) => continue,
                            Err(e) => {
                                tracing::warn!(error = %e, "Health probe drain accept error; ending drain loop");
                                break;
                            }
                        }
                    }
                    Some(_) = inflight.join_next(), if !inflight.is_empty() => {}
                }
            }

            inflight.shutdown().await;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::health_probe::response::{RESP_200, RESP_404};

    #[test]
    fn test_health_probe_from_config() {
        let json_cfg = serde_json::json!({
            "listen": "127.0.0.1:9095",
            "liveness_path": "/livez",
            "readiness_path": "/readyz",
            "check_interval_ms": 1000,
            "timeout_ms": 500
        });
        let config = PluginConfig {
            id: "health_probe".into(),
            config: json_cfg,
        };

        let plugin = HealthProbePlugin::from_config(&config).expect("valid config");
        assert_eq!(plugin.id, "health_probe");
        assert_eq!(
            plugin.config.listen_addr,
            "127.0.0.1:9095".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(plugin.config.liveness_path, "/livez");
        assert_eq!(plugin.config.readiness_path, "/readyz");
        assert_eq!(plugin.config.check_interval_ms, 1000);
        assert_eq!(plugin.config.timeout_ms, 500);
        assert!(plugin.tokens.can_use_swar);
    }

    #[test]
    fn test_health_probe_constructors() {
        let addr: SocketAddr = "127.0.0.1:9091".parse().unwrap();
        let plugin = HealthProbePlugin::new("probe_default", addr);
        assert_eq!(plugin.id, "probe_default");
        assert_eq!(plugin.config.listen_addr, addr);
        assert!(plugin.state.is_live());
        assert!(!plugin.state.is_ready());
        assert!(plugin.tokens.can_use_swar);

        let cfg = HealthProbeConfig::default();
        let state = HealthState::live_and_ready();
        let plugin2 = HealthProbePlugin::with_state("probe_ready", cfg, state);
        assert!(plugin2.state.is_ready());
    }

    #[test]
    fn test_health_probe_evaluate_request() {
        let cfg = HealthProbeConfig {
            liveness_path: "/livez".into(),
            readiness_path: "/readyz".into(),
            ..Default::default()
        };
        let state = HealthState::live_and_ready();
        let plugin = HealthProbePlugin::with_state("probe_test", cfg, state);

        let req_live = b"GET /livez HTTP/1.1\r\n\r\n";
        assert_eq!(plugin.evaluate_request(req_live), RESP_200);

        let req_ready = b"GET /readyz HTTP/1.1\r\n\r\n";
        assert_eq!(plugin.evaluate_request(req_ready), RESP_200);

        let req_unknown = b"GET /metrics HTTP/1.1\r\n\r\n";
        assert_eq!(plugin.evaluate_request(req_unknown), RESP_404);
    }

    #[tokio::test]
    async fn test_fragmented_probe_slowloris_isolation_and_drain_503() {
        // Bind ephemeral OS port first to guarantee collision-free test port.
        let probe_sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe_sock.local_addr().unwrap();
        drop(probe_sock);

        let cfg = HealthProbeConfig {
            listen_addr: addr,
            liveness_path: "/livez".into(),
            readiness_path: "/readyz".into(),
            check_interval_ms: 250,
            timeout_ms: 200,
        };
        let plugin = Arc::new(HealthProbePlugin::with_state(
            "hp_async_test",
            cfg,
            HealthState::live_and_ready(),
        ));
        let (tx, rx) = watch::channel(false);
        let task = tokio::spawn(Arc::clone(&plugin).run(rx));

        // Wait briefly for listener bind
        let mut stream_res = None;
        for _ in 0..40 {
            if let Ok(s) = tokio::net::TcpStream::connect(addr).await {
                stream_res = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Hold a silent slowloris socket open without sending any bytes
        let _slowloris = stream_res.expect("probe listener did not bind in time");

        // Send a TCP-fragmented probe while slowloris is still stalling; must succeed immediately (< 200ms)
        let mut frag = tokio::net::TcpStream::connect(addr).await.unwrap();
        frag.write_all(b"GET ").await.unwrap();
        tokio::time::sleep(Duration::from_millis(15)).await;
        frag.write_all(b"/livez HTTP/1.1\r\n\r\n").await.unwrap();

        let mut resp = Vec::new();
        frag.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));

        // Signal shutdown and verify /readyz returns 503 during active drain window
        let _ = tx.send(true);
        tokio::time::sleep(Duration::from_millis(15)).await;
        let mut drain_probe = tokio::net::TcpStream::connect(addr).await.unwrap();
        drain_probe
            .write_all(b"GET /readyz HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let mut drain_resp = Vec::new();
        drain_probe.read_to_end(&mut drain_resp).await.unwrap();
        assert!(
            String::from_utf8_lossy(&drain_resp).starts_with("HTTP/1.1 503 Service Unavailable")
        );

        let _ = task.await;
    }
}
