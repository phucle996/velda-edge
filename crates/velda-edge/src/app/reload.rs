use std::path::Path;
use std::sync::Arc;

use velda_ingress::IngressHandle;
use velda_sync::post_sync::ipc::SyncNotification;

use crate::app::config::{
    load_ai, load_containers, load_etps, load_listeners, load_plugins, load_routes, load_tls,
    load_upstreams,
};
use crate::app::profile::RuntimeProfile;
use crate::error::EdgeError;
use crate::runtime::router::build_router;
use crate::runtime::tls::{compile_tls_client, compile_tls_server};
use crate::runtime::{Runtime, RuntimeConfig, SharedRuntime};

static RELOAD_NOTIFIER: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> =
    std::sync::OnceLock::new();

pub(crate) fn get_reload_receiver() -> tokio::sync::watch::Receiver<u64> {
    RELOAD_NOTIFIER
        .get_or_init(|| {
            let (tx, _) = tokio::sync::watch::channel(0);
            tx
        })
        .subscribe()
}

pub(crate) fn notify_reload(revision: u64) {
    if let Some(tx) = RELOAD_NOTIFIER.get() {
        let _ = tx.send(revision);
    }
}

#[derive(Debug, Clone)]
pub struct ReloadOutcome {
    pub revision: u64,
    pub changed_domains: Vec<String>,
    pub listeners_changed: bool,
}

pub fn load_initial_runtime(
    runtime_dir: &Path,
    profile: &RuntimeProfile,
) -> Result<Runtime, EdgeError> {
    let has_lkg = runtime_dir.join("listeners.bin").exists()
        || runtime_dir.join("routes.bin").exists()
        || runtime_dir.join("upstreams.bin").exists()
        || runtime_dir.join("containers.bin").exists()
        || runtime_dir.join("ai.bin").exists()
        || runtime_dir.join("plugins.bin").exists()
        || runtime_dir.join("tls.bin").exists()
        || runtime_dir.join("etp.bin").exists();

    if !has_lkg {
        tracing::info!(
            path = %runtime_dir.display(),
            "No compiled LKG artifacts found yet; initializing with empty state"
        );
        return Ok(Runtime::empty());
    }

    let listeners = load_listeners(runtime_dir)?;
    let routes = load_routes(runtime_dir)?;
    let upstreams = load_upstreams(runtime_dir)?;
    let containers = load_containers(runtime_dir)?;
    let ai = load_ai(runtime_dir)?;

    velda_sync::sync::validate_streaming_policy(&listeners, &routes, &upstreams).map_err(|e| {
        EdgeError::InvalidConfig {
            detail: e.to_string(),
        }
    })?;

    let keyring =
        Arc::new(
            velda_seal::SealKeyring::from_env().map_err(|e| EdgeError::InvalidConfig {
                detail: format!("Failed to load DP seal keyring: {e}"),
            })?,
        );
    let tls = load_tls(runtime_dir)?;
    let tls_server = compile_tls_server(&tls, &profile.to_tls_server_params(), &keyring)?;
    let tls_client = compile_tls_client(&upstreams, &keyring)?;
    let router = build_router(&routes, &upstreams, &listeners)?;
    let dns_config = profile.to_dns_resolver_config();
    let upstreams_table =
        crate::upstream::build_upstreams(&upstreams, tls_client.as_ref(), &dns_config);

    if let Some(tls) = tls_server.as_ref() {
        for listener in &listeners {
            if listener.transport.protocol.eq_ignore_ascii_case("udp") {
                if listener.application.protocol.eq_ignore_ascii_case("http3")
                    || listener.application.protocol.eq_ignore_ascii_case("http")
                    || listener.application.protocol.eq_ignore_ascii_case("ai")
                {
                    let _ = crate::pipeline::http3::init_h3_engine(&listener.id, tls);
                } else if listener.application.protocol.eq_ignore_ascii_case("grpc") {
                    let _ = crate::pipeline::grpc::udp::init_grpc_udp_engine(&listener.id, tls);
                }
            }
        }
    }

    let etps = load_etps(runtime_dir)?;
    let etp_entries: Vec<velda_etp::EtpEntryConfig> = etps
        .iter()
        .map(|e| {
            e.to_entry_config_unsealed(&keyring)
                .map_err(|err| EdgeError::InvalidConfig {
                    detail: err.to_string(),
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let etp_table = Arc::new(
        velda_etp::registry::build_registry(&etp_entries).map_err(|err| {
            EdgeError::InvalidConfig {
                detail: err.to_string(),
            }
        })?,
    );
    let etp_router = Arc::new(crate::runtime::etp_router::EtpRouter::build(
        &routes, &etps, &etp_table, &keyring,
    )?);
    let artifacts_dir = runtime_dir
        .parent()
        .map(|p| p.join("artifacts"))
        .unwrap_or_else(velda_plugin::custom::artifacts_dir);
    let containers_table = Arc::new(crate::runtime::build_container_table(
        &containers,
        &artifacts_dir,
        &etp_table,
        &keyring,
    )?);
    let ai_runtime = Arc::new(crate::runtime::ai::AiGatewayRuntime::build(
        &listeners, &ai, &etp_table, &keyring, None,
    )?);

    let runtime_config = RuntimeConfig {
        listeners,
        routes,
        upstreams,
        containers,
        ai,
        plugins: load_plugins(runtime_dir)?,
        tls,
        etps,
    };

    let topo = velda_core::hardware::global_hardware_topology();
    let memory_arena = Arc::clone(velda_core::memory::global_memory_arena());
    let io_owner = memory_arena.register_owner("io_body");

    let pipelines = crate::runtime::pipeline::PipelineTable::build_with_hardware(
        &runtime_config.listeners,
        topo.available_cores,
        topo.memory_bytes,
    )?;

    let plugins = Arc::new(crate::runtime::build_plugin_table(
        &runtime_config.plugins,
        &runtime_config.routes,
        &runtime_config.upstreams,
        &runtime_config.listeners,
        &etp_table,
        &keyring,
    )?);

    let route_to_upstream = crate::runtime::build_runtime_luts(
        &runtime_config.routes,
        &runtime_config.upstreams,
        &runtime_config.containers,
        &runtime_config.etps,
    );

    Ok(Runtime {
        revision: 1,
        config: runtime_config,
        router,
        pipelines,
        upstreams: upstreams_table,
        containers: containers_table,
        route_to_upstream,
        plugins,
        tls_server,
        tls_client,
        overload: Arc::new(velda_core::hardware::OverloadTracker::with_config(
            profile.overload,
        )),
        memory_arena,
        io_owner,
        etp_table,
        etp_router,
        ai: ai_runtime,
    })
}

pub async fn apply_reload(
    shared_runtime: &SharedRuntime,
    runtime_dir: &Path,
    notif: &SyncNotification,
    engine_handle: Option<&IngressHandle>,
) -> Result<ReloadOutcome, EdgeError> {
    let current = shared_runtime.load();
    let new_revision = notif.manifest_revision.unwrap_or(current.revision + 1);
    let changed_domains = notif.changed_domains.clone();
    let rdir_stage1 = runtime_dir.to_path_buf();
    let cur_stage1 = Arc::clone(&current);

    let keyring =
        Arc::new(
            velda_seal::SealKeyring::from_env().map_err(|e| EdgeError::InvalidConfig {
                detail: format!("Failed to load DP seal keyring: {e}"),
            })?,
        );
    let keyring_stage1 = Arc::clone(&keyring);
    let (
        config,
        router,
        pipelines,
        tls_server,
        tls_client,
        upstreams,
        listeners_changed,
        routes_changed,
        upstreams_changed,
        containers_changed,
        ai_changed,
        plugins_changed,
        tls_changed,
        etps_changed,
        profile,
    ) = tokio::task::spawn_blocking(move || {
        let mut config = cur_stage1.config.clone();
        let mut tls_server = cur_stage1.tls_server.clone();

        let mut listeners_changed = false;
        let mut routes_changed = false;
        let mut upstreams_changed = false;
        let mut containers_changed = false;
        let mut ai_changed = false;
        let mut plugins_changed = false;
        let mut tls_changed = false;
        let mut etps_changed = false;

        let hw = velda_core::hardware::global_hardware_topology();
        let profile = crate::app::profile::resolve_runtime_profile(&rdir_stage1, hw);

        for domain in &changed_domains {
            match domain.as_str() {
                "listeners" => {
                    config.listeners = load_listeners(&rdir_stage1)?;
                    listeners_changed = true;
                }
                "routes" => {
                    config.routes = load_routes(&rdir_stage1)?;
                    routes_changed = true;
                }
                "upstreams" => {
                    config.upstreams = load_upstreams(&rdir_stage1)?;
                    upstreams_changed = true;
                }
                "containers" => {
                    config.containers = load_containers(&rdir_stage1)?;
                    containers_changed = true;
                }
                "ai" => {
                    config.ai = load_ai(&rdir_stage1)?;
                    ai_changed = true;
                }
                "plugins" => {
                    config.plugins = load_plugins(&rdir_stage1)?;
                    plugins_changed = true;
                }
                "tls" => {
                    config.tls = load_tls(&rdir_stage1)?;
                    tls_server = compile_tls_server(
                        &config.tls,
                        &profile.to_tls_server_params(),
                        &keyring_stage1,
                    )?;
                    tls_changed = true;
                }
                "etp" => {
                    config.etps = load_etps(&rdir_stage1)?;
                    etps_changed = true;
                }
                other => {
                    tracing::warn!(domain = %other, "Unknown domain in reload notification; skipping");
                }
            }
        }

        if routes_changed || upstreams_changed || listeners_changed {
            velda_sync::sync::validate_streaming_policy(
                &config.listeners,
                &config.routes,
                &config.upstreams,
            )
            .map_err(|e| EdgeError::InvalidConfig {
                detail: e.to_string(),
            })?;
        }

        let router = if routes_changed || upstreams_changed || listeners_changed {
            build_router(&config.routes, &config.upstreams, &config.listeners)?
        } else {
            cur_stage1.router.clone()
        };

        let pipelines = if listeners_changed {
            let topo = velda_core::hardware::global_hardware_topology();
            crate::runtime::pipeline::PipelineTable::build_with_hardware(
                &config.listeners,
                topo.available_cores,
                topo.memory_bytes,
            )?
        } else {
            cur_stage1.pipelines.clone()
        };

        let tls_client = if upstreams_changed {
            compile_tls_client(&config.upstreams, &keyring_stage1)?
        } else {
            cur_stage1.tls_client.clone()
        };

        let upstreams = if upstreams_changed {
            let dns_config = profile.to_dns_resolver_config();
            crate::upstream::build_upstreams(&config.upstreams, tls_client.as_ref(), &dns_config)
        } else {
            cur_stage1.upstreams.clone()
        };

        Ok::<_, EdgeError>((
            config,
            router,
            pipelines,
            tls_server,
            tls_client,
            upstreams,
            listeners_changed,
            routes_changed,
            upstreams_changed,
            containers_changed,
            ai_changed,
            plugins_changed,
            tls_changed,
            etps_changed,
            profile,
        ))
    })
    .await
    .map_err(|e| EdgeError::Internal(format!("Reload stage-1 task panicked: {e}")))??;

    let etp_table = if etps_changed {
        let etp_entries: Vec<velda_etp::EtpEntryConfig> = config
            .etps
            .iter()
            .map(|e| {
                e.to_entry_config_unsealed(&keyring)
                    .map_err(|err| EdgeError::InvalidConfig {
                        detail: err.to_string(),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Arc::new(
            velda_etp::registry::reconcile(&current.etp_table, &etp_entries).map_err(|err| {
                EdgeError::InvalidConfig {
                    detail: err.to_string(),
                }
            })?,
        )
    } else {
        current.etp_table.clone()
    };
    let etp_router = if etps_changed || routes_changed {
        Arc::new(crate::runtime::etp_router::EtpRouter::build(
            &config.routes,
            &config.etps,
            &etp_table,
            &keyring,
        )?)
    } else {
        current.etp_router.clone()
    };

    let cur_stage3 = shared_runtime.load();
    let rdir_stage3 = runtime_dir.to_path_buf();
    let rebuild_plugins =
        plugins_changed || routes_changed || upstreams_changed || listeners_changed || etps_changed;
    let rebuild_containers = containers_changed || etps_changed;
    let rebuild_ai = ai_changed || listeners_changed || etps_changed;
    let keyring_stage3 = Arc::clone(&keyring);
    let (candidate, bindings, route_catalog, upstream_catalog) =
        tokio::task::spawn_blocking(move || {
            let containers = if rebuild_containers {
                let artifacts_dir = rdir_stage3
                    .parent()
                    .map(|p| p.join("artifacts"))
                    .unwrap_or_else(velda_plugin::custom::artifacts_dir);
                Arc::new(crate::runtime::build_container_table(
                    &config.containers,
                    &artifacts_dir,
                    &etp_table,
                    &keyring_stage3,
                )?)
            } else {
                cur_stage3.containers.clone()
            };
            let plugins = if rebuild_plugins {
                Arc::new(crate::runtime::build_plugin_table(
                    &config.plugins,
                    &config.routes,
                    &config.upstreams,
                    &config.listeners,
                    &etp_table,
                    &keyring_stage3,
                )?)
            } else {
                cur_stage3.plugins.clone()
            };

            let ai = if rebuild_ai {
                Arc::new(crate::runtime::ai::AiGatewayRuntime::build(
                    &config.listeners,
                    &config.ai,
                    &etp_table,
                    &keyring_stage3,
                    Some(&cur_stage3.ai),
                )?)
            } else {
                cur_stage3.ai.clone()
            };

            let overload = cur_stage3.overload.clone();
            let memory_arena = cur_stage3.memory_arena.clone();
            let io_owner = cur_stage3.io_owner;
            let (route_to_upstream, route_catalog, upstream_catalog) =
                crate::runtime::prepare_runtime_luts(
                    &config.routes,
                    &config.upstreams,
                    &config.containers,
                    &config.etps,
                );
            let candidate = Runtime {
                revision: new_revision,
                config,
                router,
                pipelines,
                upstreams,
                containers,
                route_to_upstream,
                tls_server,
                tls_client,
                plugins,
                overload,
                memory_arena,
                io_owner,
                etp_table,
                etp_router,
                ai,
            };

            let tcp_cfg = profile.to_tcp_listener_config();
            let udp_cfg = profile.to_udp_socket_config();
            let bindings = candidate
                .config
                .active_bindings_with_configs(Some(&tcp_cfg), Some(&udp_cfg))?;

            Ok::<_, EdgeError>((candidate, bindings, route_catalog, upstream_catalog))
        })
        .await
        .map_err(|e| EdgeError::Internal(format!("Reload stage-3 task panicked: {e}")))??;

    let prev_runtime = shared_runtime.load_full();
    let candidate_arc = Arc::new(candidate);
    velda_router::set_global_route_catalog(route_catalog);
    velda_upstream::set_global_upstream_catalog(upstream_catalog);
    shared_runtime.store(Arc::clone(&candidate_arc));

    if let (true, Some(engine)) = (listeners_changed, engine_handle)
        && let Err(err) = engine.reconcile(bindings).await
    {
        let (_, prev_route_cat, prev_ups_cat) = crate::runtime::prepare_runtime_luts(
            &prev_runtime.config.routes,
            &prev_runtime.config.upstreams,
            &prev_runtime.config.containers,
            &prev_runtime.config.etps,
        );
        velda_router::set_global_route_catalog(prev_route_cat);
        velda_upstream::set_global_upstream_catalog(prev_ups_cat);
        shared_runtime.store(prev_runtime);
        return Err(EdgeError::Ingress(err));
    }

    if tls_changed || listeners_changed {
        let mut active_h3: Vec<&str> = Vec::new();
        let mut active_grpc_udp: Vec<&str> = Vec::new();
        for listener in &candidate_arc.config.listeners {
            if listener.transport.protocol.eq_ignore_ascii_case("udp") {
                if listener.application.protocol.eq_ignore_ascii_case("http3")
                    || listener.application.protocol.eq_ignore_ascii_case("http")
                    || listener.application.protocol.eq_ignore_ascii_case("ai")
                {
                    active_h3.push(listener.id.as_str());
                    if let Some(tls) = candidate_arc.tls_server.as_ref() {
                        let _ = crate::pipeline::http3::init_h3_engine(&listener.id, tls);
                    }
                } else if listener.application.protocol.eq_ignore_ascii_case("grpc") {
                    active_grpc_udp.push(listener.id.as_str());
                    if let Some(tls) = candidate_arc.tls_server.as_ref() {
                        let _ = crate::pipeline::grpc::udp::init_grpc_udp_engine(&listener.id, tls);
                    }
                }
            }
        }
        crate::pipeline::http3::prune_h3_engines(&active_h3);
        crate::pipeline::grpc::udp::prune_grpc_udp_engines(&active_grpc_udp);
    }

    notify_reload(new_revision);

    tracing::info!(
        revision = new_revision,
        changed_domains = ?notif.changed_domains,
        listeners_changed = listeners_changed,
        "Successfully reloaded runtime state via atomic swap"
    );

    Ok(ReloadOutcome {
        revision: new_revision,
        changed_domains: notif.changed_domains.clone(),
        listeners_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::new_shared_runtime;
    use tempfile::tempdir;
    use velda_sync::domain::listener::{
        ListenerApplicationConfig, ListenerConfig, ListenerTransportConfig,
        compile_listeners_to_binary,
    };

    #[tokio::test]
    async fn reload_atomic_swap() {
        use rcgen::generate_simple_self_signed;
        use velda_sync::domain::tls::{TlsConfig, compile_tls_to_binary};

        let tmp = tempdir().unwrap();
        let runtime_dir = tmp.path();

        let listeners = vec![ListenerConfig {
            id: "http-reloaded".into(),
            address: "127.0.0.1:8080".into(),
            transport: ListenerTransportConfig {
                protocol: "tcp".into(),
            },
            application: ListenerApplicationConfig {
                protocol: "http1".into(),
                streaming: velda_sync::StreamingMode::DISABLED,
            },
            tls: Default::default(),
            http1: None,
            http2: None,
            grpc: None,
            http3: None,
            raw: None,
            ai: None,
            telemetry_sampling: Some(
                velda_sync::domain::listener::ListenerTelemetrySamplingConfig { rate: 1.0 },
            ),
            xdp: None,
        }];
        let l_bin = compile_listeners_to_binary(&listeners, 10, [0u8; 32]).unwrap();
        std::fs::write(runtime_dir.join("listeners.bin"), l_bin).unwrap();

        let cert = generate_simple_self_signed(vec!["api.example.com".into()]).unwrap();
        let tls = vec![TlsConfig {
            id: "tls-api".into(),
            sni: vec![],
            cert_pem: cert.cert.pem(),
            key_pem: cert.signing_key.serialize_pem(),
            client_ca_pem: None,
            versions: vec!["tls1.3".into()],
            alpn: vec!["h2".into()],
        }];
        let t_bin = compile_tls_to_binary(&tls, 1, [0u8; 32]).unwrap();
        std::fs::write(runtime_dir.join("tls.bin"), t_bin).unwrap();

        let shared = new_shared_runtime(Runtime::empty());
        assert_eq!(shared.load().revision, 0);

        let notif = SyncNotification {
            manifest_revision: Some(42),
            changed_domains: vec!["listeners".into(), "tls".into()],
        };

        let outcome = apply_reload(&shared, runtime_dir, &notif, None)
            .await
            .unwrap();
        assert_eq!(outcome.revision, 42);
        assert!(outcome.listeners_changed);
        assert_eq!(shared.load().revision, 42);
        assert_eq!(shared.load().config.listeners[0].id, "http-reloaded");
        assert_eq!(shared.load().config.tls[0].sni, vec!["api.example.com"]);
        assert!(shared.load().tls_server.is_some());
    }

    #[tokio::test]
    async fn reload_etp_reconcile() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use velda_etp::EtpPoolSettings;
        use velda_sync::domain::etp::{EtpFile, EtpSyncConfig, compile_etps};

        async fn spawn_echo() -> (u16, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 64];
                        loop {
                            match stream.read(&mut buf).await {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    if stream.write_all(&buf[..n]).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }
            });
            (port, handle)
        }

        let (port_unchanged, h_unchanged) = spawn_echo().await;
        let (port_v1, h_v1) = spawn_echo().await;
        let (port_v2, h_v2) = spawn_echo().await;

        let tmp = tempdir().unwrap();
        let runtime_dir = tmp.path();

        let etp_v1 = EtpFile {
            schema_version: 1,
            revision: 1,
            etps: vec![
                EtpSyncConfig {
                    id: "redis-unchanged".into(),
                    kind: "redis".into(),
                    security: velda_etp::EtpTransportSecurity::Plain,
                    pool: EtpPoolSettings {
                        prewarm: 0,
                        connect_timeout_ms: 2000,
                        idle_timeout_ms: 60_000,
                    },
                    tls: None,
                    settings: serde_json::json!({ "host": "127.0.0.1", "port": port_unchanged }),
                    connection_key: String::new(),
                    connection_secret: String::new(),
                },
                EtpSyncConfig {
                    id: "loki-mutated".into(),
                    kind: "loki".into(),
                    security: velda_etp::EtpTransportSecurity::Plain,
                    pool: EtpPoolSettings {
                        prewarm: 0,
                        connect_timeout_ms: 2000,
                        idle_timeout_ms: 60_000,
                    },
                    tls: None,
                    settings: serde_json::json!({ "host": "127.0.0.1", "port": port_v1 }),
                    connection_key: String::new(),
                    connection_secret: String::new(),
                },
            ],
        };
        std::fs::write(runtime_dir.join("etp.bin"), compile_etps(&etp_v1).unwrap()).unwrap();

        let shared = new_shared_runtime(Runtime::empty());
        let notif1 = SyncNotification {
            manifest_revision: Some(1),
            changed_domains: vec!["etp".into()],
        };
        apply_reload(&shared, runtime_dir, &notif1, None)
            .await
            .unwrap();

        let rt1 = shared.load_full();
        let unchanged_ptr_1 = Arc::as_ptr(rt1.etp_table.entries.get("redis-unchanged").unwrap());
        let mutated_ptr_1 = Arc::as_ptr(rt1.etp_table.entries.get("loki-mutated").unwrap());

        let velda_etp::EtpBackend::Loki(loki_v1) =
            &rt1.etp_table.entries.get("loki-mutated").unwrap().backend
        else {
            panic!("expected Loki backend");
        };
        let mut inflight_lease = loki_v1.acquire().await.unwrap();

        let etp_v2 = EtpFile {
            schema_version: 1,
            revision: 2,
            etps: vec![
                etp_v1.etps[0].clone(),
                EtpSyncConfig {
                    id: "loki-mutated".into(),
                    kind: "loki".into(),
                    security: velda_etp::EtpTransportSecurity::Plain,
                    pool: EtpPoolSettings {
                        prewarm: 0,
                        connect_timeout_ms: 2000,
                        idle_timeout_ms: 60_000,
                    },
                    tls: None,
                    settings: serde_json::json!({ "host": "127.0.0.1", "port": port_v2 }),
                    connection_key: String::new(),
                    connection_secret: String::new(),
                },
            ],
        };
        std::fs::write(runtime_dir.join("etp.bin"), compile_etps(&etp_v2).unwrap()).unwrap();

        let notif2 = SyncNotification {
            manifest_revision: Some(2),
            changed_domains: vec!["etp".into()],
        };
        let outcome = apply_reload(&shared, runtime_dir, &notif2, None)
            .await
            .unwrap();
        assert_eq!(outcome.revision, 2);

        let rt2 = shared.load_full();
        let unchanged_ptr_2 = Arc::as_ptr(rt2.etp_table.entries.get("redis-unchanged").unwrap());
        let mutated_ptr_2 = Arc::as_ptr(rt2.etp_table.entries.get("loki-mutated").unwrap());

        assert_eq!(unchanged_ptr_1, unchanged_ptr_2);
        assert_ne!(mutated_ptr_1, mutated_ptr_2);

        let velda_etp::loki::LokiConn::Http(ref mut inflight_stream) = *inflight_lease else {
            panic!("expected HTTP LokiConn");
        };
        inflight_stream.write_all(b"inflight").await.unwrap();
        let mut buf = [0u8; 8];
        inflight_stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"inflight");
        drop(inflight_lease);

        let velda_etp::EtpBackend::Loki(loki_v2) =
            &rt2.etp_table.entries.get("loki-mutated").unwrap().backend
        else {
            panic!("expected Loki backend");
        };
        let mut new_lease = loki_v2.acquire().await.unwrap();
        let velda_etp::loki::LokiConn::Http(ref mut new_stream) = *new_lease else {
            panic!("expected HTTP LokiConn");
        };
        new_stream.write_all(b"reloaded").await.unwrap();
        new_stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"reloaded");

        h_unchanged.abort();
        h_v1.abort();
        h_v2.abort();
    }
}
