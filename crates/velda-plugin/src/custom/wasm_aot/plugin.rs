use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use velda_core::{Action, HeaderWorkspace, L7Request, L7Response, RequestState};
use wasmtime::Module;

use super::config::{CustomFailMode, CustomWasmConfig, validate_custom_wasm_config};
use super::engine::{
    ExecutionOutcome, PHASE_POST_RESPONSE, PHASE_PRE_ROUTE, PHASE_PRE_UPSTREAM, current_arch_tag,
    execute_custom_wasm, load_vldc_bytes, load_vldc_file, next_plugin_uid, precompile_wasm_to_vldc,
    prewarm_slots_on_current_core,
};
use super::meta::{BodyMode, HeaderMode, VeldaMeta};
use crate::capability::{AccessLevel, PluginCapability, SupportedProtocols};
use crate::config::PluginConfig;
use crate::error::PluginError;
use crate::post_response::PostResponsePlugin;
use crate::pre_route::PreRoutePlugin;
use crate::pre_upstream::PreUpstreamPlugin;

pub struct CustomWasmPlugin {
    id: String,
    uid: u64,
    artifact_sha256: String,
    module: Module,
    meta: VeldaMeta,
    fuel_limit: u64,
    fail_mode: CustomFailMode,
    params: Arc<BTreeMap<String, String>>,
    warm_slots_per_core: usize,
    input_task_weight: u8,
    run_in_background: bool,
}

impl CustomWasmPlugin {
    pub fn from_config_with_dir(
        config: &PluginConfig,
        artifacts_dir: &Path,
    ) -> Result<Self, PluginError> {
        let cfg = validate_custom_wasm_config(&config.id, &config.config)?;
        let cwasm_path = artifacts_dir.join(format!(
            "{}.{}.cwasm",
            cfg.artifact_sha256,
            current_arch_tag()
        ));
        let (meta, module) = load_vldc_file(&cwasm_path)?;
        Self::from_parts(config.id.clone(), cfg, meta, module)
    }

    pub fn from_wasm_bytes(
        id: impl Into<String>,
        cfg: CustomWasmConfig,
        wasm: &[u8],
    ) -> Result<Self, PluginError> {
        let (meta, vldc) = precompile_wasm_to_vldc(wasm)?;
        let (loaded_meta, module) = load_vldc_bytes(&vldc)?;
        debug_assert_eq!(meta, loaded_meta);
        Self::from_parts(id.into(), cfg, loaded_meta, module)
    }

    fn from_parts(
        id: String,
        cfg: CustomWasmConfig,
        meta: VeldaMeta,
        module: Module,
    ) -> Result<Self, PluginError> {
        let warm_slots_per_core = cfg.warm_slots_per_core as usize;
        Ok(Self {
            id,
            uid: next_plugin_uid(),
            artifact_sha256: cfg.artifact_sha256,
            module,
            meta,
            fuel_limit: cfg.fuel_limit,
            fail_mode: cfg.fail_mode,
            params: Arc::new(cfg.params),
            warm_slots_per_core,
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

    #[inline]
    pub fn artifact_sha256(&self) -> &str {
        &self.artifact_sha256
    }

    #[inline]
    pub fn meta(&self) -> VeldaMeta {
        self.meta
    }

    #[inline]
    pub fn fuel_limit(&self) -> u64 {
        self.fuel_limit
    }

    #[inline]
    pub fn warm_slots_per_core(&self) -> usize {
        self.warm_slots_per_core
    }

    pub fn prewarm_current_core(&self) -> Result<(), PluginError> {
        prewarm_slots_on_current_core(
            self.uid,
            &self.module,
            self.meta,
            &self.params,
            self.warm_slots_per_core,
        )
    }

    pub fn compute_capability(&self) -> PluginCapability {
        let header = match self.meta.header_mode {
            HeaderMode::None => AccessLevel::None,
            HeaderMode::Ref | HeaderMode::Clone => AccessLevel::Read,
            HeaderMode::RefMut | HeaderMode::CloneMut => AccessLevel::Write,
        };
        let payload = match self.meta.body_mode {
            BodyMode::None => AccessLevel::None,
            BodyMode::Clone => AccessLevel::Read,
            BodyMode::CloneMut => AccessLevel::Write,
        };
        PluginCapability { header, payload }
    }

    fn run_request(&self, phase: u32, req: &mut L7Request, capture_logs: bool) -> ExecutionOutcome {
        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req.state.client_ip, &mut ip_buf);
        let path = req.uri.path().as_bytes();
        let query = req.uri.query().unwrap_or("").as_bytes();
        execute_custom_wasm(
            self.uid,
            &self.module,
            self.meta,
            &self.params,
            self.fuel_limit,
            self.fail_mode,
            self.warm_slots_per_core.max(2),
            phase,
            req.method,
            0,
            path,
            query,
            &ip_buf[..ip_len],
            &mut req.headers,
            &mut req.body,
            None,
            capture_logs,
        )
    }

    pub fn simulate_request(&self, phase: u32, req: &mut L7Request) -> ExecutionOutcome {
        self.run_request(phase, req, true)
    }

    pub fn simulate_response(
        &self,
        req_state: &RequestState,
        resp: &mut L7Response,
    ) -> ExecutionOutcome {
        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req_state.client_ip, &mut ip_buf);
        let status_u16 = resp.status.as_u16();
        execute_custom_wasm(
            self.uid,
            &self.module,
            self.meta,
            &self.params,
            self.fuel_limit,
            self.fail_mode,
            self.warm_slots_per_core.max(2),
            PHASE_POST_RESPONSE,
            req_state.method,
            status_u16,
            b"",
            b"",
            &ip_buf[..ip_len],
            &mut resp.headers,
            &mut resp.body,
            Some(&mut resp.status),
            true,
        )
    }
}

impl PreRoutePlugin for CustomWasmPlugin {
    fn id(&self) -> &str {
        &self.id
    }

    fn on_request(&self, req: &mut L7Request) -> Action {
        self.run_request(PHASE_PRE_ROUTE, req, false).action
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
        self.run_request(PHASE_PRE_UPSTREAM, req, false).action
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
        let status_u16 = resp.status.as_u16();
        let _ = execute_custom_wasm(
            self.uid,
            &self.module,
            self.meta,
            &self.params,
            self.fuel_limit,
            self.fail_mode,
            self.warm_slots_per_core.max(2),
            PHASE_POST_RESPONSE,
            req_state.method,
            status_u16,
            b"",
            b"",
            &ip_buf[..ip_len],
            &mut resp.headers,
            &mut resp.body,
            Some(&mut resp.status),
            false,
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
