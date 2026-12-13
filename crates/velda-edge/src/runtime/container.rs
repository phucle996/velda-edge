use std::path::Path;
use std::sync::Arc;

use bytes::Bytes;
use http::StatusCode;
use velda_container::{
    BakedEnvTable, BakedEtpTable, ContainerFailMode, ContainerImage, ContainerLease,
    ContainerOutcome, ContainerPool, ETP_ERR_INVALID_BINDING, ETP_ERR_MALFORMED_REQUEST,
    PHASE_PRE_UPSTREAM, PendingEtpCall, PoolAcquireError, RequestInput, SliceStart, SliceStep,
    decode_etp_request, encode_etp_response,
};
use velda_core::{Action, L7Request, L7Response};
use velda_etp::{EtpInstance, EtpInvokeReq, EtpRegistry};
use velda_observability::{
    CONTAINER_ACTION_CONTINUE, CONTAINER_ACTION_REJECT, CONTAINER_ACTION_RESPOND,
    ContainerCompletion, TelemetryRecord, global_metrics, global_telemetry_store,
};
use velda_sync::domain::container::ContainerSyncConfig;

use crate::error::EdgeError;

pub struct ContainerWorker {
    pub id: String,
    pool: ContainerPool,
    image: ContainerImage,
    fail_mode: ContainerFailMode,
    baked_env: BakedEnvTable,
    baked_etp: BakedEtpTable,
    etp_bindings: Box<[Arc<EtpInstance>]>,
    max_request_body_bytes: u32,
    slice_fuel: u64,
    reset_memory_on_reuse: bool,
}

impl std::fmt::Debug for ContainerWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerWorker")
            .field("id", &self.id)
            .field("pool_id", &self.pool.pool_id())
            .field("max_request_body_bytes", &self.max_request_body_bytes)
            .finish()
    }
}

impl ContainerWorker {
    pub fn from_config(
        cfg: &ContainerSyncConfig,
        artifacts_dir: &Path,
        etp_registry: &EtpRegistry,
    ) -> Result<Self, EdgeError> {
        Self::from_config_with_keyring(
            cfg,
            artifacts_dir,
            etp_registry,
            &velda_seal::SealKeyring::empty(),
        )
    }

    pub fn from_config_with_keyring(
        cfg: &ContainerSyncConfig,
        artifacts_dir: &Path,
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Self, EdgeError> {
        let wasm_path = artifacts_dir.join(format!("{}.wasm", cfg.artifact_sha256));
        let wasm_bytes = std::fs::read(&wasm_path).map_err(|e| EdgeError::InvalidConfig {
            detail: format!(
                "Container '{}': failed to read artifact '{}': {e}",
                cfg.id,
                wasm_path.display()
            ),
        })?;
        Self::from_wasm_bytes_with_keyring(cfg, &wasm_bytes, etp_registry, keyring)
    }

    pub fn from_wasm_bytes(
        cfg: &ContainerSyncConfig,
        wasm: &[u8],
        etp_registry: &EtpRegistry,
    ) -> Result<Self, EdgeError> {
        Self::from_wasm_bytes_with_keyring(
            cfg,
            wasm,
            etp_registry,
            &velda_seal::SealKeyring::empty(),
        )
    }

    pub fn from_wasm_bytes_with_keyring(
        cfg: &ContainerSyncConfig,
        wasm: &[u8],
        etp_registry: &EtpRegistry,
        keyring: &velda_seal::SealKeyring,
    ) -> Result<Self, EdgeError> {
        let image = ContainerImage::from_wasm_serverless(
            wasm,
            cfg.container_limits(),
            cfg.max_request_body_bytes,
        )
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Container '{}': {e}", cfg.id),
        })?;
        let seal_key = std::env::var("VELDA_EDGE_SEAL_KEY").ok();
        let aad = velda_seal::aad_container(&cfg.id);
        let baked_env = BakedEnvTable::build_with_keyring(
            &cfg.env,
            Some(keyring),
            aad.as_bytes(),
            seal_key.as_deref(),
        )
        .map_err(|e| EdgeError::InvalidConfig {
            detail: format!("Container '{}': {e}", cfg.id),
        })?;

        let mut etp_bindings = Vec::with_capacity(cfg.etps.len());
        let mut etp_entries: Vec<(&str, &str)> = Vec::with_capacity(cfg.etps.len());
        for etp_id in &cfg.etps {
            let inst =
                etp_registry
                    .entries
                    .get(etp_id)
                    .ok_or_else(|| EdgeError::InvalidConfig {
                        detail: format!(
                            "Container '{}' references unknown ETP '{}'",
                            cfg.id, etp_id
                        ),
                    })?;
            etp_entries.push((etp_id.as_str(), inst.kind.as_str()));
            etp_bindings.push(Arc::clone(inst));
        }
        let baked_etp =
            BakedEtpTable::build(&etp_entries).map_err(|e| EdgeError::InvalidConfig {
                detail: format!("Container '{}': {e}", cfg.id),
            })?;

        let pool =
            ContainerPool::new(cfg.max_concurrency_per_core, cfg.idle_ttl_ms).map_err(|e| {
                EdgeError::InvalidConfig {
                    detail: format!("Container '{}': {e}", cfg.id),
                }
            })?;
        Ok(Self {
            id: cfg.id.clone(),
            pool,
            image,
            fail_mode: cfg.fail_mode,
            baked_env,
            baked_etp,
            etp_bindings: etp_bindings.into_boxed_slice(),
            max_request_body_bytes: cfg.max_request_body_bytes,
            slice_fuel: cfg.slice_fuel,
            reset_memory_on_reuse: cfg.reset_memory_on_reuse,
        })
    }

    #[inline(always)]
    pub const fn max_request_body_bytes(&self) -> u32 {
        self.max_request_body_bytes
    }

    pub fn reclaim_idle_current_core(&self, now_ms: u64) -> usize {
        self.pool.reclaim_idle_current_core(now_ms)
    }

    fn acquire_slot(&self) -> Result<ContainerLease, L7Response> {
        self.pool
            .acquire(|| {
                self.image
                    .instantiate_with_env_and_etp(self.baked_env.as_bytes(), &self.baked_etp)
            })
            .map_err(|err| match err {
                PoolAcquireError::ConcurrencyLimit => L7Response::from_bytes(
                    StatusCode::TOO_MANY_REQUESTS,
                    Bytes::from_static(b"Container Concurrency Limit Exceeded"),
                ),
                PoolAcquireError::Instantiate(_) => L7Response::from_bytes(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Bytes::from_static(b"Container Instantiation Error"),
                ),
            })
    }

    pub async fn handle_http(&self, req: &mut L7Request) -> L7Response {
        let mut lease = match self.acquire_slot() {
            Ok(l) => l,
            Err(resp) => return resp,
        };

        let mut ip_buf = [0u8; 48];
        let ip_len = format_client_ip(req.state.client_ip, &mut ip_buf);
        let path = req.uri.path().as_bytes().to_vec();
        let query = req.uri.query().unwrap_or("").as_bytes().to_vec();
        let input = RequestInput {
            state: &req.state,
            phase: PHASE_PRE_UPSTREAM,
            method: req.method,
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

        let inst = lease.instance_mut();
        let use_fiber =
            !self.etp_bindings.is_empty() || self.image.limits().max_fuel > self.slice_fuel;
        let outcome = if use_fiber {
            let (mut run, mut step) = match inst.start_http_slice(
                &self.image,
                &input,
                self.slice_fuel,
                &mut req.headers,
                &mut req.body,
                None,
            ) {
                SliceStart::Done(done) => (*done, None),
                SliceStart::Yielded(run) => (
                    ContainerOutcome {
                        action: Action::Continue,
                        telemetry: Default::default(),
                        logs: Vec::new(),
                    },
                    Some((run, SliceStep::Yielded { yields: 1 })),
                ),
                SliceStart::PendingEtp(run, call) => (
                    ContainerOutcome {
                        action: Action::Continue,
                        telemetry: Default::default(),
                        logs: Vec::new(),
                    },
                    Some((run, SliceStep::PendingEtp(call))),
                ),
            };
            if let Some((mut run_state, mut cur_step)) = step.take() {
                run = loop {
                    match cur_step {
                        SliceStep::Done(done) => break *done,
                        SliceStep::Yielded { .. } => {
                            tokio::task::yield_now().await;
                            cur_step = inst.resume_http_slice(
                                &self.image,
                                &input,
                                &mut run_state,
                                &mut req.headers,
                                &mut req.body,
                                None,
                            );
                        }
                        SliceStep::PendingEtp(call) => {
                            let reply = self.dispatch_etp_call(&call).await;
                            cur_step = inst.resume_http_slice_etp(
                                &self.image,
                                &input,
                                &mut run_state,
                                reply.as_deref().map_err(|&c| c),
                                &mut req.headers,
                                &mut req.body,
                                None,
                            );
                        }
                    }
                };
            }
            run
        } else {
            inst.execute_http(&self.image, &input, &mut req.headers, &mut req.body, None)
        };
        if let Some(trap) = outcome.telemetry.trap {
            if let velda_container::ContainerTrap::OutOfMemory {
                current_bytes,
                requested_bytes,
                limit_bytes,
                func_idx,
            } = trap
            {
                tracing::error!(
                    container = %self.id,
                    current_bytes,
                    requested_bytes,
                    limit_bytes,
                    func_idx,
                    fuel_used = outcome.telemetry.fuel_used,
                    etp_calls = outcome.telemetry.etp_calls,
                    "OOMKilled: container exceeded max_memory_bytes; evicting instance from pool"
                );
            } else {
                tracing::warn!(
                    container = %self.id,
                    trap = ?trap,
                    fuel_used = outcome.telemetry.fuel_used,
                    etp_calls = outcome.telemetry.etp_calls,
                    "container execution trapped; evicting instance from pool"
                );
            }
        } else if self.reset_memory_on_reuse {
            if let Err(e) = lease.instance_mut().reset_dirty_memory(&self.image) {
                tracing::warn!(
                    container = %self.id,
                    error = %e,
                    "container dirty-memory reset failed; evicting instance from pool"
                );
            } else {
                lease.mark_completed();
            }
        } else {
            lease.mark_completed();
        }

        self.record_observability(&input, &outcome);

        match outcome.action {
            Action::Respond(resp) => resp,
            Action::Status(reason) => {
                let status = match reason {
                    velda_core::Reason::BadRequest => StatusCode::BAD_REQUEST,
                    velda_core::Reason::Unauthorized => StatusCode::UNAUTHORIZED,
                    velda_core::Reason::Forbidden => StatusCode::FORBIDDEN,
                    velda_core::Reason::RouteNotFound => StatusCode::NOT_FOUND,
                    velda_core::Reason::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                    velda_core::Reason::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                    velda_core::Reason::ServiceUnavailable => StatusCode::SERVICE_UNAVAILABLE,
                    velda_core::Reason::UpstreamTimeout => StatusCode::GATEWAY_TIMEOUT,
                    _ => StatusCode::INTERNAL_SERVER_ERROR,
                };
                L7Response::from_bytes(status, Bytes::new())
            }
            Action::Continue | Action::Delay { .. } => {
                L7Response::from_bytes(StatusCode::OK, Bytes::new())
            }
        }
    }

    async fn dispatch_etp_call(&self, call: &PendingEtpCall) -> Result<Vec<u8>, i32> {
        let Some(etp) = self.etp_bindings.get(call.binding_idx as usize) else {
            return Err(ETP_ERR_INVALID_BINDING);
        };
        let Ok(view) = decode_etp_request(&call.request) else {
            return Err(ETP_ERR_MALFORMED_REQUEST);
        };
        let resp = etp
            .invoke(&EtpInvokeReq {
                verb: view.verb,
                flags: view.flags,
                target: view.target,
                meta: &view.meta,
                body: view.body,
            })
            .await;
        let meta_slices: Vec<(&[u8], &[u8])> = resp
            .meta
            .iter()
            .map(|(k, v)| (k.as_slice(), v.as_slice()))
            .collect();
        Ok(encode_etp_response(
            resp.status,
            resp.flags,
            &meta_slices,
            &resp.body,
        ))
    }

    fn record_observability(&self, input: &RequestInput<'_>, outcome: &ContainerOutcome) {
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
                self.pool.pool_id() as u32,
                input.phase as u16,
                action_code as u16,
                trap_code as u16,
                &self.id,
            );
            telemetry_store.emit(&span);
        }
    }
}

#[derive(Debug, Default)]
pub struct ContainerTable {
    entries: Box<[Arc<ContainerWorker>]>,
}

impl ContainerTable {
    #[inline(always)]
    pub fn get(&self, target_id: u16) -> Option<&Arc<ContainerWorker>> {
        if !velda_core::is_container_target(target_id) {
            return None;
        }
        self.entries
            .get(velda_core::container_target_index(target_id))
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub fn build_container_table(
    configs: &[ContainerSyncConfig],
    artifacts_dir: &Path,
    etp_registry: &EtpRegistry,
) -> Result<ContainerTable, EdgeError> {
    build_container_table_with_keyring(
        configs,
        artifacts_dir,
        etp_registry,
        &velda_seal::SealKeyring::empty(),
    )
}

pub fn build_container_table_with_keyring(
    configs: &[ContainerSyncConfig],
    artifacts_dir: &Path,
    etp_registry: &EtpRegistry,
    keyring: &velda_seal::SealKeyring,
) -> Result<ContainerTable, EdgeError> {
    if configs.len() > velda_core::MAX_CONTAINER_TARGETS {
        return Err(EdgeError::InvalidConfig {
            detail: format!(
                "Container count {} exceeds maximum {}",
                configs.len(),
                velda_core::MAX_CONTAINER_TARGETS
            ),
        });
    }
    let mut entries = Vec::with_capacity(configs.len());
    for cfg in configs {
        entries.push(Arc::new(ContainerWorker::from_config_with_keyring(
            cfg,
            artifacts_dir,
            etp_registry,
            keyring,
        )?));
    }
    Ok(ContainerTable {
        entries: entries.into_boxed_slice(),
    })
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
