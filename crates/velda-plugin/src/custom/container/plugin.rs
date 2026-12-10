use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustc_hash::FxHashMap;
use velda_container::{
    BodyMode, ContainerImage, ContainerInstance, ContainerLimits, ContainerOutcome, HeaderMode,
    PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM, RequestInput, VeldaMeta,
};
use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};
use velda_observability::{
    CONTAINER_ACTION_CONTINUE, CONTAINER_ACTION_REJECT, CONTAINER_ACTION_RESPOND,
    ContainerCompletion, TelemetryRecord, global_metrics, global_telemetry_store,
};

use super::config::{CustomFailMode, CustomWasmConfig, validate_custom_wasm_config};
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

static NEXT_PLUGIN_UID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static LOCAL_INSTANCES: RefCell<FxHashMap<u64, ContainerInstance>> =
        RefCell::new(FxHashMap::default());
}

pub struct CustomWasmPlugin {
    id: String,
    uid: u64,
    artifact_sha256: String,
    image: ContainerImage,
    fail_mode: CustomFailMode,
    params: Arc<BTreeMap<String, String>>,
    input_task_weight: u8,
    run_in_background: bool,
}

impl CustomWasmPlugin {
    pub fn from_config_with_dir(
        config: &PluginConfig,
        artifacts_dir: &Path,
    ) -> Result<Self, PluginError> {
        let cfg = validate_custom_wasm_config(&config.id, &config.config)?;
        let wasm_path = artifacts_dir.join(format!("{}.wasm", cfg.artifact_sha256));
        let wasm_bytes = std::fs::read(&wasm_path).map_err(|e| {
            PluginError::Config(format!(
                "Failed to read container artifact '{}': {e}",
                wasm_path.display()
            ))
        })?;
        Self::from_wasm_bytes(config.id.clone(), cfg, &wasm_bytes)
    }

    pub fn from_wasm_bytes(
        id: impl Into<String>,
        cfg: CustomWasmConfig,
        wasm: &[u8],
    ) -> Result<Self, PluginError> {
        let limits = cfg.container_limits();
        let image = ContainerImage::from_wasm(wasm, limits)
            .map_err(|e| PluginError::Config(e.to_string()))?;
        Ok(Self {
            id: id.into(),
            uid: NEXT_PLUGIN_UID.fetch_add(1, Ordering::Relaxed),
            artifact_sha256: cfg.artifact_sha256,
            image,
            fail_mode: cfg.fail_mode,
            params: Arc::new(cfg.params),
            input_task_weight: cfg.task_weight,
            run_in_background: cfg.run_in_background,
        })
    }

    #[inline]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[inline]
    pub fn code_task_weight(&self) -> u8 {
        0
    }

    #[inline]
    pub fn input_task_weight(&self) -> u8 {
        self.input_task_weight
    }

    #[inline]
    pub fn run_in_background(&self) -> bool {
        self.run_in_background
    }

    #[inline]
    pub fn artifact_sha256(&self) -> &str {
        &self.artifact_sha256
    }

    #[inline]
    pub fn meta(&self) -> VeldaMeta {
        self.image.meta()
    }

    #[inline]
    pub fn limits(&self) -> ContainerLimits {
        self.image.limits()
    }

    pub fn prewarm_current_core(&self) -> Result<(), PluginError> {
        LOCAL_INSTANCES.with(|cell| {
            let mut map = cell.borrow_mut();
            if map.contains_key(&self.uid) {
                return Ok(());
            }
            let inst = self
                .image
                .instantiate()
                .map_err(|e| PluginError::Config(e.to_string()))?;
            map.insert(self.uid, inst);
            Ok(())
        })
    }

    pub fn spawn_task_with_weight(
        self: Arc<Self>,
        handle: &crate::task::TaskHandle,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
        weight: u8,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if weight == 0 {
            return None;
        }
        let plugin = self;
        Some(crate::task::spawn_task(
            handle,
            crate::task::Task {
                name: "custom_wasm_bg",
                task_weight: weight,
                fut: async move {
                    let _ = plugin.prewarm_current_core();
                    while shutdown.changed().await.is_ok() {
                        if *shutdown.borrow() {
                            break;
                        }
                    }
                },
            },
        ))
    }

    pub fn compute_capability(&self) -> PluginCapability {
        let meta = self.image.meta();
        let header = match meta.header_mode {
            HeaderMode::None => AccessLevel::None,
            HeaderMode::Ref | HeaderMode::Clone => AccessLevel::Read,
            HeaderMode::RefMut | HeaderMode::CloneMut => AccessLevel::Write,
        };
        let payload = match meta.body_mode {
            BodyMode::None => AccessLevel::None,
            BodyMode::Clone => AccessLevel::Read,
            BodyMode::CloneMut => AccessLevel::Write,
        };
        PluginCapability { header, payload }
    }

    fn execute_with_local(
        &self,
        input: &RequestInput<'_>,
        headers: &mut HeaderWorkspace,
        body: &mut velda_core::Body,
        out_status: Option<&mut http::StatusCode>,
        emit_observability: bool,
    ) -> ContainerOutcome {
        let outcome = LOCAL_INSTANCES.with(|cell| {
            let mut map = cell.borrow_mut();
            if let std::collections::hash_map::Entry::Vacant(slot) = map.entry(self.uid) {
                match self.image.instantiate() {
                    Ok(inst) => {
                        slot.insert(inst);
                    }
                    Err(_) => {
                        return ContainerOutcome {
                            action: if input.phase == PHASE_POST_RESPONSE
                                || self.fail_mode == CustomFailMode::FailOpen
                            {
                                Action::Continue
                            } else {
                                Action::Respond(L7Response::from_bytes(
                                    http::StatusCode::INTERNAL_SERVER_ERROR,
                                    bytes::Bytes::from_static(b"Container Instantiation Error"),
                                ))
                            },
                            telemetry: Default::default(),
                            logs: Vec::new(),
                        };
                    }
                }
            }
            let inst = map.get_mut(&self.uid).unwrap();
            inst.execute_http(&self.image, &self.params, input, headers, body, out_status)
        });

        if emit_observability {
            let action_code = match &outcome.action {
                Action::Continue => CONTAINER_ACTION_CONTINUE,
                Action::Respond(_) => CONTAINER_ACTION_RESPOND,
                Action::Status(_) | Action::Delay { .. } => CONTAINER_ACTION_REJECT,
            };
            let trap_code = outcome.telemetry.trap.map_or(0, |t| t.kind_id());
            global_metrics().record_container_completion(&ContainerCompletion {
                duration_ns: outcome.telemetry.duration_ns,
                fuel_used: outcome.telemetry.fuel_used,
                host_calls: outcome.telemetry.host_calls,
                dirty_pages: outcome.telemetry.dirty_pages,
                log_bytes: outcome.telemetry.log_bytes,
                log_truncated: outcome.telemetry.log_truncated,
                action_code,
                trap_code,
            });

            let telemetry_store = global_telemetry_store();
            if telemetry_store.has_trace_subscribers() {
                let span = TelemetryRecord::container_span(
                    velda_core::request_id::entropy(input.state.request_id),
                    input.state.ingress_time_nanos,
                    input.state.route_id,
                    outcome.telemetry.start_ns,
                    outcome.telemetry.duration_ns,
                    outcome.telemetry.fuel_used,
                    outcome.telemetry.host_calls,
                    outcome.telemetry.dirty_pages,
                    self.uid as u32,
                    input.phase as u16,
                    action_code as u16,
                    trap_code as u16,
                    &self.id,
                );
                telemetry_store.emit(&span);
            }
        }

        outcome
    }

    fn run_request(
        &self,
        phase: u32,
        req: &mut L7Request,
        emit_observability: bool,
        capture_logs: bool,
    ) -> ContainerOutcome {
        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req.state.client_ip, &mut ip_buf);
        let input = RequestInput {
            state: &req.state,
            phase,
            method: req.method,
            status: 0,
            path: req.uri.path().as_bytes(),
            query: req.uri.query().unwrap_or("").as_bytes(),
            client_ip: &ip_buf[..ip_len],
            fail_mode: self.fail_mode,
            fuel_limit: self.image.limits().max_fuel,
            need_start_ns: emit_observability && global_telemetry_store().has_trace_subscribers(),
            emit_log_store: emit_observability,
            capture_logs,
        };
        self.execute_with_local(
            &input,
            &mut req.headers,
            &mut req.body,
            None,
            emit_observability,
        )
    }

    pub fn simulate_request(&self, phase: u32, req: &mut L7Request) -> ContainerOutcome {
        self.run_request(phase, req, false, true)
    }

    pub fn simulate_response(
        &self,
        req_state: &RequestState,
        resp: &mut L7Response,
    ) -> ContainerOutcome {
        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req_state.client_ip, &mut ip_buf);
        let input = RequestInput {
            state: req_state,
            phase: PHASE_POST_RESPONSE,
            method: req_state.method,
            status: resp.status.as_u16(),
            path: b"",
            query: b"",
            client_ip: &ip_buf[..ip_len],
            fail_mode: self.fail_mode,
            fuel_limit: self.image.limits().max_fuel,
            need_start_ns: false,
            emit_log_store: false,
            capture_logs: true,
        };
        self.execute_with_local(
            &input,
            &mut resp.headers,
            &mut resp.body,
            Some(&mut resp.status),
            false,
        )
    }
}

impl PreRoutePlugin for CustomWasmPlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_request(&self, req: &mut L7Request) -> Action {
        self.run_request(PHASE_PRE_ROUTE, req, true, false).action
    }

    fn capability(&self) -> PluginCapability {
        self.compute_capability()
    }

    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }

    fn task_weight(&self) -> u8 {
        0
    }
}

impl PreUpstreamPlugin for CustomWasmPlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        self.run_request(PHASE_PRE_UPSTREAM, req, true, false)
            .action
    }

    fn capability(&self) -> PluginCapability {
        self.compute_capability()
    }

    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }

    fn task_weight(&self) -> u8 {
        0
    }
}

impl PostResponsePlugin for CustomWasmPlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_response(
        &self,
        req_state: &RequestState,
        _req_headers: &HeaderWorkspace,
        resp: &mut L7Response,
    ) {
        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req_state.client_ip, &mut ip_buf);
        let input = RequestInput {
            state: req_state,
            phase: PHASE_POST_RESPONSE,
            method: req_state.method,
            status: resp.status.as_u16(),
            path: b"",
            query: b"",
            client_ip: &ip_buf[..ip_len],
            fail_mode: self.fail_mode,
            fuel_limit: self.image.limits().max_fuel,
            need_start_ns: global_telemetry_store().has_trace_subscribers(),
            emit_log_store: true,
            capture_logs: false,
        };
        let _ = self.execute_with_local(
            &input,
            &mut resp.headers,
            &mut resp.body,
            Some(&mut resp.status),
            true,
        );
    }

    fn capability(&self) -> PluginCapability {
        self.compute_capability()
    }

    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::ALL_HTTP
    }

    fn task_weight(&self) -> u8 {
        0
    }
}

#[inline]
fn format_client_ip(ip: u128, out: &mut [u8; 48]) -> usize {
    if ip == 0 {
        return 0;
    }
    if let Some(v4) = velda_core::lut::ip::is_ipv4_mapped_u128(ip) {
        let (buf, len) = velda_core::lut::ip::format_ipv4_bytes(v4);
        out[..len].copy_from_slice(&buf[..len]);
        len
    } else {
        let (buf, len) = velda_core::lut::ip::format_ipv6_bytes(ip);
        out[..len].copy_from_slice(&buf[..len]);
        len
    }
}
