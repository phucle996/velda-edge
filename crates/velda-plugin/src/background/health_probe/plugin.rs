use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::config::PluginConfig;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use velda_core::WorkerHeartbeats;

use super::response::{HealthProbeTokens, RequestHead, eval_fallback, eval_swar};
use super::state::HealthState;
use crate::background::{BackgroundPlane, BackgroundPlugin};
use crate::error::PluginError;

const MAX_INFLIGHT_PROBES: usize = 32;
const MAX_INFLIGHT_PER_IP: u8 = 16;

struct ProbeInflightTracker {
    ip_counts: Vec<(IpAddr, u8)>,
    inflight: JoinSet<IpAddr>,
}

impl ProbeInflightTracker {
    fn new() -> Self {
        Self {
            ip_counts: Vec::with_capacity(MAX_INFLIGHT_PROBES),
            inflight: JoinSet::new(),
        }
    }

    fn release_ip(&mut self, ip: IpAddr) {
        if let Some(pos) = self.ip_counts.iter().position(|(addr, _)| *addr == ip) {
            if self.ip_counts[pos].1 <= 1 {
                self.ip_counts.swap_remove(pos);
            } else {
                self.ip_counts[pos].1 -= 1;
            }
        }
    }

    fn try_reserve_ip(&mut self, ip: IpAddr) -> bool {
        if let Some((_, count)) = self.ip_counts.iter_mut().find(|(addr, _)| *addr == ip) {
            if *count >= MAX_INFLIGHT_PER_IP {
                return false;
            }
            *count += 1;
        } else {
            self.ip_counts.push((ip, 1));
        }
        true
    }

    async fn admit_and_spawn(
        &mut self,
        plugin: Arc<HealthProbePlugin>,
        stream: tokio::net::TcpStream,
        peer: SocketAddr,
        timeout_duration: Duration,
    ) {
        let ip = peer.ip();
        if !self.try_reserve_ip(ip) {
            drop(stream);
            return;
        }
        if self.inflight.len() >= MAX_INFLIGHT_PROBES
            && let Some(Ok(done_ip)) = self.inflight.join_next().await
        {
            self.release_ip(done_ip);
        }
        self.inflight.spawn(async move {
            let _ = tokio::time::timeout(
                timeout_duration,
                HealthProbePlugin::handle_connection(
                    &plugin.config,
                    &plugin.state,
                    &plugin.tokens,
                    stream,
                ),
            )
            .await;
            ip
        });
    }
}

struct ManagementTcpGuard {
    bg_id: String,
}

impl Drop for ManagementTcpGuard {
    fn drop(&mut self) {
        velda_sock::socket::global_socket_manager().release_management_tcp(&self.bg_id);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthProbeConfig {
    pub listen_addr: SocketAddr,
    pub liveness_path: String,
    pub readiness_path: String,
    pub check_interval_ms: u64,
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

pub struct HealthProbePlugin {
    id: String,
    config: HealthProbeConfig,
    state: HealthState,
    tokens: HealthProbeTokens,
    heartbeats: OnceLock<Arc<WorkerHeartbeats>>,
}

impl HealthProbePlugin {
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

        let tokens = HealthProbeTokens::from_paths(&cfg.liveness_path, &cfg.readiness_path);
        Ok(Self {
            id: config.id.clone(),
            config: HealthProbeConfig {
                listen_addr,
                liveness_path: cfg.liveness_path,
                readiness_path: cfg.readiness_path,
                check_interval_ms: cfg.check_interval_ms,
                timeout_ms: cfg.timeout_ms,
            },
            state: HealthState::new(),
            tokens,
            heartbeats: OnceLock::new(),
        })
    }

    async fn handle_connection(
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
    fn plane(&self) -> BackgroundPlane {
        BackgroundPlane::Management
    }

    #[inline(always)]
    fn task_weight(&self) -> u8 {
        1
    }

    #[inline(always)]
    fn health_state(&self) -> Option<&HealthState> {
        Some(&self.state)
    }

    fn attach_worker_heartbeats(&self, heartbeats: Arc<WorkerHeartbeats>) {
        let _ = self.heartbeats.set(heartbeats);
    }

    fn mgmt_config_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.id.hash(&mut hasher);
        self.config.listen_addr.hash(&mut hasher);
        self.config.liveness_path.hash(&mut hasher);
        self.config.readiness_path.hash(&mut hasher);
        self.config.check_interval_ms.hash(&mut hasher);
        self.config.timeout_ms.hash(&mut hasher);
        hasher.finish()
    }

    fn spawn_task(
        self: Arc<Self>,
        handle: &crate::task::TaskHandle,
        shutdown: watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let weight = self.task_weight();
        let id = self.id.clone();
        Some(crate::task::spawn_task(
            handle,
            crate::task::Task {
                name: "health_probe",
                task_weight: weight,
                fut: async move {
                    if let Err(e) = Arc::clone(&self).execute(shutdown).await {
                        tracing::error!(plugin = %id, error = %e, "Health probe exited with error");
                    }
                },
            },
        ))
    }
}

impl HealthProbePlugin {
    async fn execute(
        self: Arc<Self>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<(), PluginError> {
        let bg_id = format!("health_probe:{}", self.id);
        let (ip, port_be) = velda_sock::socket_addr_to_raw(self.config.listen_addr);
        let std_listener = velda_sock::socket::global_socket_manager()
            .acquire_management_tcp(ip, port_be, &bg_id)
            .map_err(|e| {
                PluginError::Config(format!(
                    "Failed to acquire health probe management socket for {}: {e}",
                    self.config.listen_addr
                ))
            })?;
        let _socket_guard = ManagementTcpGuard { bg_id };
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
            watchdog = self.heartbeats.get().is_some(),
            "Health & readiness probe service listening"
        );

        let timeout_duration = Duration::from_millis(self.config.timeout_ms);
        let mut tracker = ProbeInflightTracker::new();
        self.state.set_ready(true);

        let traffic_handles = crate::hook::traffic_runtime_handles();
        let auto_watchdog = self.heartbeats.get().is_none() && !traffic_handles.is_empty();
        if auto_watchdog {
            let hb = Arc::new(WorkerHeartbeats::new(traffic_handles.len()));
            hb.stamp_all(velda_core::clock::now_unix_nanos());
            let _ = self.heartbeats.set(hb);
        }

        let stall_ns = self
            .config
            .check_interval_ms
            .saturating_mul(2)
            .max(1000)
            .saturating_mul(1_000_000);
        let watchdog_period =
            Duration::from_millis((self.config.check_interval_ms / 4).clamp(50, 250));
        let mut watchdog_tick = tokio::time::interval(watchdog_period);
        watchdog_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        if let Some(hb) = self.heartbeats.get() {
            hb.stamp_all(velda_core::clock::now_unix_nanos());
        }

        loop {
            tokio::select! {
                res = listener.accept() => {
                    let (stream, peer) = match res {
                        Ok(conn) => conn,
                        Err(e) => {
                            tracing::warn!(error = %e, "Health probe accept error");
                            continue;
                        }
                    };
                    tracker
                        .admit_and_spawn(Arc::clone(&self), stream, peer, timeout_duration)
                        .await;
                }
                Some(res) = tracker.inflight.join_next(), if !tracker.inflight.is_empty() => {
                    if let Ok(done_ip) = res {
                        tracker.release_ip(done_ip);
                    }
                }
                _ = watchdog_tick.tick(), if self.heartbeats.get().is_some() => {
                    let Some(hb) = self.heartbeats.get() else {
                        continue;
                    };
                    self.state
                        .set_live(hb.all_alive(velda_core::clock::now_unix_nanos(), stall_ns));
                    if !auto_watchdog {
                        continue;
                    }
                    for (worker_id, slot) in traffic_handles.iter().enumerate() {
                        if let Some(rt_handle) = slot.get() {
                            let hb_clone = Arc::clone(hb);
                            rt_handle.spawn(async move {
                                hb_clone.touch(worker_id, velda_core::clock::now_unix_nanos());
                            });
                        }
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        tracing::info!("Health probe received shutdown signal; entering draining state");
                        self.state.set_draining(true);
                        break;
                    }
                }
            }
        }

        let drain_sleep = tokio::time::sleep(Duration::from_millis(
            self.config.check_interval_ms.min(500),
        ));
        tokio::pin!(drain_sleep);
        loop {
            tokio::select! {
                _ = &mut drain_sleep => break,
                res = listener.accept() => {
                    match res {
                        Ok((stream, peer)) => {
                            tracker
                                .admit_and_spawn(Arc::clone(&self), stream, peer, timeout_duration)
                                .await;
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
                Some(res) = tracker.inflight.join_next(), if !tracker.inflight.is_empty() => {
                    if let Ok(done_ip) = res {
                        tracker.release_ip(done_ip);
                    }
                }
            }
        }

        tracker.inflight.shutdown().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_plugin(id: &str, cfg: HealthProbeConfig) -> Arc<HealthProbePlugin> {
        let state = HealthState::new();
        state.set_ready(true);
        let tokens = HealthProbeTokens::from_paths(&cfg.liveness_path, &cfg.readiness_path);
        Arc::new(HealthProbePlugin {
            id: id.into(),
            config: cfg,
            state,
            tokens,
            heartbeats: OnceLock::new(),
        })
    }

    #[test]
    fn from_config() {
        let config = PluginConfig {
            id: "health_probe".into(),
            kind: "health_probe".into(),
            config: serde_json::json!({
                "listen": "127.0.0.1:9095",
                "liveness_path": "/livez",
                "readiness_path": "/readyz",
                "check_interval_ms": 1000,
                "timeout_ms": 500
            }),
        };

        let plugin = HealthProbePlugin::from_config(&config).expect("valid config");
        assert_eq!(plugin.id, "health_probe");
        assert_eq!(plugin.config.listen_addr, "127.0.0.1:9095".parse().unwrap());
        assert!(plugin.tokens.can_use_swar);
    }

    #[test]
    fn inflight_ip_cap() {
        let mut tracker = ProbeInflightTracker::new();
        let attacker: IpAddr = "10.0.0.99".parse().unwrap();
        let kubelet: IpAddr = "127.0.0.1".parse().unwrap();

        for _ in 0..MAX_INFLIGHT_PER_IP {
            assert!(tracker.try_reserve_ip(attacker));
        }
        assert!(!tracker.try_reserve_ip(attacker));
        assert!(tracker.try_reserve_ip(kubelet));

        tracker.release_ip(attacker);
        assert!(tracker.try_reserve_ip(attacker));
    }

    #[tokio::test]
    async fn serve_and_drain() {
        let probe_sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe_sock.local_addr().unwrap();
        drop(probe_sock);

        let plugin = test_plugin(
            "hp_async_test",
            HealthProbeConfig {
                listen_addr: addr,
                liveness_path: "/livez".into(),
                readiness_path: "/readyz".into(),
                check_interval_ms: 250,
                timeout_ms: 200,
            },
        );
        let (tx, rx) = watch::channel(false);
        let task = tokio::spawn(Arc::clone(&plugin).execute(rx));

        let mut slowloris = None;
        for _ in 0..40 {
            if let Ok(s) = tokio::net::TcpStream::connect(addr).await {
                slowloris = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _slowloris = slowloris.expect("probe listener did not bind");

        let mut frag = tokio::net::TcpStream::connect(addr).await.unwrap();
        frag.write_all(b"GET ").await.unwrap();
        tokio::time::sleep(Duration::from_millis(15)).await;
        frag.write_all(b"/livez HTTP/1.1\r\n\r\n").await.unwrap();

        let mut resp = Vec::new();
        frag.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));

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

    #[tokio::test]
    async fn watchdog_stall() {
        let probe_sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe_sock.local_addr().unwrap();
        drop(probe_sock);

        let hb = Arc::new(WorkerHeartbeats::new(2));
        hb.stamp_all(velda_core::clock::now_unix_nanos());

        let plugin = test_plugin(
            "hp_watchdog_test",
            HealthProbeConfig {
                listen_addr: addr,
                liveness_path: "/livez".into(),
                readiness_path: "/readyz".into(),
                check_interval_ms: 200,
                timeout_ms: 150,
            },
        );
        plugin.attach_worker_heartbeats(Arc::clone(&hb));

        let (tx, rx) = watch::channel(false);
        let task = tokio::spawn(Arc::clone(&plugin).execute(rx));

        for _ in 0..40 {
            if tokio::net::TcpStream::connect(addr).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        hb.touch(0, velda_core::clock::now_unix_nanos());
        hb.touch(1, 1);
        tokio::time::sleep(Duration::from_millis(90)).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /livez HTTP/1.1\r\n\r\n").await.unwrap();
        let mut r = Vec::new();
        s.read_to_end(&mut r).await.unwrap();
        assert!(String::from_utf8_lossy(&r).starts_with("HTTP/1.1 503 Service Unavailable"));

        hb.stamp_all(velda_core::clock::now_unix_nanos());
        tokio::time::sleep(Duration::from_millis(90)).await;
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /livez HTTP/1.1\r\n\r\n").await.unwrap();
        let mut r = Vec::new();
        s.read_to_end(&mut r).await.unwrap();
        assert!(String::from_utf8_lossy(&r).starts_with("HTTP/1.1 200 OK"));

        let _ = tx.send(true);
        let _ = task.await;
    }
}
