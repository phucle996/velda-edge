use std::cell::RefCell;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use velda_container::{
    BakedEnvTable, BodyMode, ContainerImage, ContainerInstance, ContainerLimits, ContainerOutcome,
    ETP_ERR_DISABLED, HeaderMode, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM,
    RequestInput, SliceStart, SliceStep, VeldaMeta,
};
use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};
use velda_observability::{
    CONTAINER_ACTION_CONTINUE, CONTAINER_ACTION_REJECT, CONTAINER_ACTION_RESPOND,
    ContainerCompletion, TelemetryRecord, global_metrics, global_telemetry_store,
};

use super::config::{CustomFailMode, CustomScriptConfig, validate_custom_script_config};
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

struct HeavySlot {
    instance: ContainerInstance,
    last_used_ms: u64,
}

struct HeavyCorePool {
    generation: u64,
    in_use_mask: u64,
    valid_mask: u64,
    slots: Vec<Option<HeavySlot>>,
    releases_since_sweep: u16,
}

impl HeavyCorePool {
    fn new(generation: u64, max_concurrency: u16) -> Self {
        let cap = (max_concurrency as usize).clamp(1, 64);
        let valid_mask = if cap >= 64 {
            u64::MAX
        } else {
            (1u64 << cap) - 1
        };
        let mut slots = Vec::with_capacity(cap);
        slots.resize_with(cap, || None);
        Self {
            generation,
            in_use_mask: 0,
            valid_mask,
            slots,
            releases_since_sweep: 0,
        }
    }

    fn reclaim_idle(&mut self, now_ms: u64, idle_ttl_ms: u64) -> usize {
        if idle_ttl_ms == 0 {
            return 0;
        }
        let mut reclaimed = 0usize;
        for (bit, slot) in self.slots.iter_mut().enumerate() {
            if (self.in_use_mask & (1u64 << bit)) != 0 {
                continue;
            }
            if let Some(s) = slot
                && now_ms.saturating_sub(s.last_used_ms) >= idle_ttl_ms
            {
                *slot = None;
                reclaimed += 1;
            }
        }
        reclaimed
    }
}

struct HeavySlotLease {
    plugin_slot: usize,
    generation: u64,
    bit: usize,
    idle_ttl_ms: u64,
    instance: Option<ContainerInstance>,
    completed: bool,
}

impl Drop for HeavySlotLease {
    fn drop(&mut self) {
        let mut inst = self.instance.take();
        if !self.completed
            && let Some(ref mut i) = inst
        {
            i.abort_http_slice();
        }
        let now_ms = velda_core::clock::coarse_millis();
        HEAVY_POOLS.with(|cell| {
            let mut pools = cell.borrow_mut();
            if let Some(Some(pool)) = pools.get_mut(self.plugin_slot)
                && pool.generation == self.generation
            {
                pool.in_use_mask &= !(1u64 << self.bit);
                if let Some(i) = inst {
                    pool.slots[self.bit] = Some(HeavySlot {
                        instance: i,
                        last_used_ms: now_ms,
                    });
                }
                pool.releases_since_sweep = pool.releases_since_sweep.wrapping_add(1);
                if pool.releases_since_sweep.is_multiple_of(32) {
                    pool.reclaim_idle(now_ms, self.idle_ttl_ms);
                }
            }
        });
    }
}

thread_local! {
    static LOCAL_SLOTS: RefCell<Vec<Option<LocalSlot>>> = const { RefCell::new(Vec::new()) };
    static HEAVY_POOLS: RefCell<Vec<Option<HeavyCorePool>>> = const { RefCell::new(Vec::new()) };
}

pub struct CustomScriptPlugin {
    id: String,
    slot_idx: u16,
    generation: u64,
    artifact_sha256: String,
    image: ContainerImage,
    fail_mode: CustomFailMode,
    baked_env: BakedEnvTable,
    slice_fuel: u64,
    max_concurrency_per_core: u16,
    idle_ttl_ms: u64,
    input_task_weight: u8,
    run_in_background: bool,
}

impl Drop for CustomScriptPlugin {
    fn drop(&mut self) {
        free_slot(self.slot_idx);
    }
}

impl CustomScriptPlugin {
    pub fn from_config_with_dir(
        config: &PluginConfig,
        artifacts_dir: &Path,
    ) -> Result<Self, PluginError> {
        let cfg = validate_custom_script_config(&config.id, &config.config)?;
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
        cfg: CustomScriptConfig,
        wasm: &[u8],
    ) -> Result<Self, PluginError> {
        let limits = cfg.container_limits();
        let image = ContainerImage::from_wasm(wasm, limits)
            .map_err(|e| PluginError::Config(e.to_string()))?;
        let seal_key = std::env::var("VELDA_EDGE_SEAL_KEY").ok();
        let baked_env = BakedEnvTable::build(&cfg.env, seal_key.as_deref())
            .map_err(|e| PluginError::Config(e.to_string()))?;
        let (slot_idx, generation) = alloc_slot()?;
        Ok(Self {
            id: id.into(),
            slot_idx,
            generation,
            artifact_sha256: cfg.artifact_sha256,
            image,
            fail_mode: cfg.fail_mode,
            baked_env,
            slice_fuel: cfg.slice_fuel,
            max_concurrency_per_core: cfg.max_concurrency_per_core,
            idle_ttl_ms: cfg.idle_ttl_ms,
            input_task_weight: cfg.task_weight,
            run_in_background: cfg.run_in_background,
        })
    }

    #[inline(always)]
    pub fn is_heavy_sliced(&self) -> bool {
        self.image.limits().max_fuel > self.slice_fuel
    }

    pub fn reclaim_idle_current_core(&self, now_ms: u64) -> usize {
        let idx = self.slot_idx as usize;
        HEAVY_POOLS.with(|cell| {
            let mut pools = cell.borrow_mut();
            if let Some(Some(pool)) = pools.get_mut(idx)
                && pool.generation == self.generation
            {
                return pool.reclaim_idle(now_ms, self.idle_ttl_ms);
            }
            0
        })
    }

    fn acquire_heavy_slot(&self) -> Result<HeavySlotLease, Action> {
        let idx = self.slot_idx as usize;
        let acquired = HEAVY_POOLS.with(|cell| {
            let mut pools = cell.borrow_mut();
            if idx >= pools.len() {
                pools.resize_with(idx + 1, || None);
            }
            let needs_init = match pools[idx] {
                Some(ref p) => p.generation != self.generation,
                None => true,
            };
            if needs_init {
                pools[idx] = Some(HeavyCorePool::new(
                    self.generation,
                    self.max_concurrency_per_core,
                ));
            }
            let pool = pools[idx].as_mut().unwrap();
            let free = pool.valid_mask & !pool.in_use_mask;
            if free == 0 {
                return None;
            }
            let bit = free.trailing_zeros() as usize;
            pool.in_use_mask |= 1u64 << bit;
            let existing = pool.slots[bit].take().map(|s| s.instance);
            Some((bit, existing))
        });

        let Some((bit, existing)) = acquired else {
            return Err(Action::Respond(L7Response::from_bytes(
                http::StatusCode::TOO_MANY_REQUESTS,
                bytes::Bytes::from_static(b"Container Concurrency Limit Exceeded"),
            )));
        };

        let instance = match existing {
            Some(i) => i,
            None => match self.image.instantiate_with_env(self.baked_env.as_bytes()) {
                Ok(i) => i,
                Err(_) => {
                    HEAVY_POOLS.with(|cell| {
                        let mut pools = cell.borrow_mut();
                        if let Some(Some(pool)) = pools.get_mut(idx)
                            && pool.generation == self.generation
                        {
                            pool.in_use_mask &= !(1u64 << bit);
                        }
                    });
                    return Err(if self.fail_mode == CustomFailMode::FailOpen {
                        Action::Continue
                    } else {
                        Action::Respond(L7Response::from_bytes(
                            http::StatusCode::INTERNAL_SERVER_ERROR,
                            bytes::Bytes::from_static(b"Container Instantiation Error"),
                        ))
                    });
                }
            },
        };

        Ok(HeavySlotLease {
            plugin_slot: idx,
            generation: self.generation,
            bit,
            idle_ttl_ms: self.idle_ttl_ms,
            instance: Some(instance),
            completed: false,
        })
    }

    async fn run_request_sliced_async(&self, phase: u32, req: &mut L7Request) -> Action {
        let mut lease = match self.acquire_heavy_slot() {
            Ok(l) => l,
            Err(action) => return action,
        };

        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req.state.client_ip, &mut ip_buf);
        let path = req.uri.path().as_bytes().to_vec();
        let query = req.uri.query().unwrap_or("").as_bytes().to_vec();
        let input = RequestInput {
            state: &req.state,
            phase,
            method: req.state.method,
            status: 0,
            path: &path,
            query: &query,
            client_ip: &ip_buf[..ip_len],
            fail_mode: self.fail_mode,
            fuel_limit: self.image.limits().max_fuel,
            need_start_ns: global_telemetry_store().has_trace_subscribers(),
            emit_log_store: true,
            capture_logs: false,
        };

        let inst = lease.instance.as_mut().unwrap();
        let outcome = match inst.start_http_slice(
            &self.image,
            &input,
            self.slice_fuel,
            &mut req.headers,
            &mut req.body,
            None,
        ) {
            SliceStart::Done(done) => done,
            SliceStart::Yielded(mut run) => loop {
                tokio::task::yield_now().await;
                match inst.resume_http_slice(
                    &self.image,
                    &input,
                    &mut run,
                    &mut req.headers,
                    &mut req.body,
                    None,
                ) {
                    SliceStep::Yielded { .. } => continue,
                    SliceStep::PendingEtp(_) => {
                        match inst.resume_http_slice_etp(
                            &self.image,
                            &input,
                            &mut run,
                            Err(ETP_ERR_DISABLED),
                            &mut req.headers,
                            &mut req.body,
                            None,
                        ) {
                            SliceStep::Yielded { .. } | SliceStep::PendingEtp(_) => continue,
                            SliceStep::Done(done) => break done,
                        }
                    }
                    SliceStep::Done(done) => break done,
                }
            },
            SliceStart::PendingEtp(mut run, _) => loop {
                match inst.resume_http_slice_etp(
                    &self.image,
                    &input,
                    &mut run,
                    Err(ETP_ERR_DISABLED),
                    &mut req.headers,
                    &mut req.body,
                    None,
                ) {
                    SliceStep::Yielded { .. } => {
                        tokio::task::yield_now().await;
                        if let SliceStep::Done(done) = inst.resume_http_slice(
                            &self.image,
                            &input,
                            &mut run,
                            &mut req.headers,
                            &mut req.body,
                            None,
                        ) {
                            break done;
                        }
                    }
                    SliceStep::PendingEtp(_) => continue,
                    SliceStep::Done(done) => break done,
                }
            },
        };
        lease.completed = true;

        self.record_outcome_observability(&input, &outcome);
        outcome.action
    }

    fn record_outcome_observability(&self, input: &RequestInput<'_>, outcome: &ContainerOutcome) {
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
                name: "custom_script_bg",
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
                return entry
                    .instance
                    .execute_http(&self.image, input, headers, body, out_status);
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

impl PreRoutePlugin for CustomScriptPlugin {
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

impl PreUpstreamPlugin for CustomScriptPlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_upstream_request(&self, req: &mut L7Request, _targets: &mut u32) -> Action {
        self.run_request(PHASE_PRE_UPSTREAM, req, true, false)
            .action
    }

    #[inline(always)]
    fn try_on_upstream_request(&self, req: &mut L7Request, targets: &mut u32) -> Option<Action> {
        if self.is_heavy_sliced() {
            return None;
        }
        Some(self.on_upstream_request(req, targets))
    }

    fn on_upstream_request_async<'a>(
        &'a self,
        req: &'a mut L7Request,
        _targets: &'a mut u32,
    ) -> Pin<Box<dyn Future<Output = Action> + Send + 'a>> {
        if !self.is_heavy_sliced() {
            let action = self
                .run_request(PHASE_PRE_UPSTREAM, req, true, false)
                .action;
            return Box::pin(async move { action });
        }
        Box::pin(self.run_request_sliced_async(PHASE_PRE_UPSTREAM, req))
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

impl PostResponsePlugin for CustomScriptPlugin {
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
