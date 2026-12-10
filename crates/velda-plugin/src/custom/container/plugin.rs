use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use velda_container::{
    BakedEnvTable, BodyMode, ContainerImage, ContainerInstance, ContainerLimits, ContainerOutcome,
    HeaderMode, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM, RequestInput, VeldaMeta,
};
use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};
use velda_observability::{
    CONTAINER_ACTION_CONTINUE, CONTAINER_ACTION_REJECT, CONTAINER_ACTION_RESPOND,
    ContainerCompletion, TelemetryRecord, global_metrics, global_telemetry_store,
};

use super::config::{CustomContainerConfig, CustomFailMode, validate_custom_container_config};
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

struct SlotAllocator {
    next_slot: u16,
    next_gen: u64,
    free: Vec<u16>,
}

static SLOT_ALLOC: Mutex<SlotAllocator> = Mutex::new(SlotAllocator {
    next_slot: 0,
    next_gen: 1,
    free: Vec::new(),
});

fn alloc_slot() -> Result<(u16, u64), PluginError> {
    let mut guard = SLOT_ALLOC.lock().unwrap();
    let slot = if let Some(reused) = guard.free.pop() {
        reused
    } else {
        let s = guard.next_slot;
        guard.next_slot = s
            .checked_add(1)
            .ok_or_else(|| PluginError::Config("Exceeded u16 container slot limit".into()))?;
        s
    };
    let generation = guard.next_gen;
    guard.next_gen = generation.wrapping_add(1).max(1);
    Ok((slot, generation))
}

fn free_slot(slot: u16) {
    if let Ok(mut guard) = SLOT_ALLOC.lock() {
        guard.free.push(slot);
    }
}

struct LocalSlot {
    generation: u64,
    instance: ContainerInstance,
}

thread_local! {
    static LOCAL_SLOTS: RefCell<Vec<Option<LocalSlot>>> = const { RefCell::new(Vec::new()) };
}

pub struct CustomContainerPlugin {
    id: String,
    slot_idx: u16,
    generation: u64,
    artifact_sha256: String,
    image: ContainerImage,
    fail_mode: CustomFailMode,
    params: Arc<BTreeMap<String, String>>,
    baked_env: BakedEnvTable,
    input_task_weight: u8,
    run_in_background: bool,
}

impl Drop for CustomContainerPlugin {
    fn drop(&mut self) {
        free_slot(self.slot_idx);
    }
}

impl CustomContainerPlugin {
    pub fn from_config_with_dir(
        config: &PluginConfig,
        artifacts_dir: &Path,
    ) -> Result<Self, PluginError> {
        let cfg = validate_custom_container_config(&config.id, &config.config)?;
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
        cfg: CustomContainerConfig,
        wasm: &[u8],
    ) -> Result<Self, PluginError> {
        let limits = cfg.container_limits();
        let image = ContainerImage::from_wasm(wasm, limits)
            .map_err(|e| PluginError::Config(e.to_string()))?;
        let seal_key = std::env::var("VELDA_EDGE_SEAL_KEY").ok();
        let baked_env = BakedEnvTable::build(&cfg.env, &cfg.secrets, seal_key.as_deref())
            .map_err(|e| PluginError::Config(e.to_string()))?;
        let (slot_idx, generation) = alloc_slot()?;
        Ok(Self {
            id: id.into(),
            slot_idx,
            generation,
            artifact_sha256: cfg.artifact_sha256,
            image,
            fail_mode: cfg.fail_mode,
            params: Arc::new(cfg.params),
            baked_env,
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
        let idx = self.slot_idx as usize;
        LOCAL_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if idx >= slots.len() {
                slots.resize_with(idx + 1, || None);
            }
            if let Some(ref existing) = slots[idx]
                && existing.generation == self.generation
            {
                return Ok(());
            }
            let inst = self
                .image
                .instantiate_with_env(self.baked_env.as_bytes())
                .map_err(|e| PluginError::Config(e.to_string()))?;
            slots[idx] = Some(LocalSlot {
                generation: self.generation,
                instance: inst,
            });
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
                name: "custom_container_bg",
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

    #[cold]
    #[inline(never)]
    fn execute_cold_instantiate(
        &self,
        slots: &mut Vec<Option<LocalSlot>>,
        input: &RequestInput<'_>,
        headers: &mut HeaderWorkspace,
        body: &mut velda_core::Body,
        out_status: Option<&mut http::StatusCode>,
    ) -> ContainerOutcome {
        let idx = self.slot_idx as usize;
        if idx >= slots.len() {
            slots.resize_with(idx + 1, || None);
        }
        match self.image.instantiate_with_env(self.baked_env.as_bytes()) {
            Ok(inst) => {
                slots[idx] = Some(LocalSlot {
                    generation: self.generation,
                    instance: inst,
                });
                slots[idx].as_mut().unwrap().instance.execute_http(
                    &self.image,
                    &self.params,
                    input,
                    headers,
                    body,
                    out_status,
                )
            }
            Err(_) => ContainerOutcome {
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
            },
        }
    }

    fn execute_with_local(
        &self,
        input: &RequestInput<'_>,
        headers: &mut HeaderWorkspace,
        body: &mut velda_core::Body,
        out_status: Option<&mut http::StatusCode>,
        emit_observability: bool,
    ) -> ContainerOutcome {
        let idx = self.slot_idx as usize;
        let outcome = LOCAL_SLOTS.with(|cell| {
            let mut slots = cell.borrow_mut();
            if let Some(Some(entry)) = slots.get_mut(idx)
                && entry.generation == self.generation
            {
                return entry.instance.execute_http(
                    &self.image,
                    &self.params,
                    input,
                    headers,
                    body,
                    out_status,
                );
            }
            self.execute_cold_instantiate(&mut slots, input, headers, body, out_status)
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
                    self.slot_idx as u32,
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

impl PreRoutePlugin for CustomContainerPlugin {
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

impl PreUpstreamPlugin for CustomContainerPlugin {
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

impl PostResponsePlugin for CustomContainerPlugin {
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
