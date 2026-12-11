use bytes::Bytes;
use http::StatusCode;
use http::header::{HeaderName, HeaderValue};
use velda_core::{Action, Body, HeaderWorkspace, HttpMethod, L7Response, RequestState};

use crate::error::{ContainerError, ContainerTrap};
use crate::etp::{BakedEtpTable, ETP_ERR_INTERNAL, ETP_ERR_OUTPUT_TOO_SMALL, PendingEtpCall};
use crate::host::{ContainerHostCtx, ContainerTelemetry};
#[cfg(target_arch = "x86_64")]
use crate::jit_x86_64::{NativeModule, NativeSliceState, SliceExecResult, compile_x86_64};
use crate::limits::ContainerLimits;
use crate::memory::ContainerArena;
use crate::meta::VeldaMeta;
use crate::validator::{ValidatedModule, decode_and_validate, decode_and_validate_serverless};
use crate::vm::{VmSliceResult, VmSliceState, execute_vm, resume_vm_slice, start_vm_slice};

pub const CTX_HEADER_LEN: usize = 96;
pub const META_SCRATCH_LEN: usize = 4096;
pub const MIN_MUT_LOG_LEN: usize = 4096;

pub const PHASE_PRE_ROUTE: u32 = 0;
pub const PHASE_PRE_UPSTREAM: u32 = 1;
pub const PHASE_POST_RESPONSE: u32 = 2;

pub const ACTION_CONTINUE: i32 = 0;
pub const ACTION_RESPOND: i32 = 1;
pub const ACTION_REJECT: i32 = 2;

pub const OP_HEADER_SET: u8 = 1;
pub const OP_HEADER_DEL: u8 = 2;
pub const OP_BODY_SET: u8 = 3;
pub const OP_RESPOND: u8 = 4;
pub const OP_REJECT: u8 = 5;
pub const OP_SET_STATUS: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecBackend {
    NativeX86_64,
    PortableVm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerFailMode {
    FailClosed,
    FailOpen,
}

pub struct ContainerImage {
    pub module: ValidatedModule,
    #[cfg(target_arch = "x86_64")]
    native: Option<NativeModule>,
    pub backend: ExecBackend,
}

impl ContainerImage {
    fn from_validated(module: ValidatedModule) -> Self {
        #[cfg(target_arch = "x86_64")]
        let (native, backend) = match compile_x86_64(&module) {
            Ok(nm) => (Some(nm), ExecBackend::NativeX86_64),
            Err(_) => (None, ExecBackend::PortableVm),
        };
        #[cfg(not(target_arch = "x86_64"))]
        let backend = ExecBackend::PortableVm;

        Self {
            module,
            #[cfg(target_arch = "x86_64")]
            native,
            backend,
        }
    }

    pub fn from_wasm(wasm: &[u8], limits: ContainerLimits) -> Result<Self, ContainerError> {
        Ok(Self::from_validated(decode_and_validate(wasm, limits)?))
    }

    pub fn from_wasm_serverless(
        wasm: &[u8],
        limits: ContainerLimits,
        max_body_bytes: u32,
    ) -> Result<Self, ContainerError> {
        Ok(Self::from_validated(decode_and_validate_serverless(
            wasm,
            limits,
            max_body_bytes,
        )?))
    }

    #[inline]
    pub fn meta(&self) -> VeldaMeta {
        self.module.meta
    }

    #[inline]
    pub fn limits(&self) -> ContainerLimits {
        self.module.limits
    }

    #[inline]
    pub fn native_code_bytes(&self) -> usize {
        #[cfg(target_arch = "x86_64")]
        if let Some(ref nm) = self.native {
            return nm.code_bytes_len();
        }
        0
    }

    pub fn instantiate(&self) -> Result<ContainerInstance, ContainerError> {
        self.instantiate_with_env(&[])
    }

    pub fn instantiate_with_env(
        &self,
        baked_env: &[u8],
    ) -> Result<ContainerInstance, ContainerError> {
        self.instantiate_with_env_and_etp(baked_env, &BakedEtpTable::empty())
    }

    pub fn instantiate_with_env_and_etp(
        &self,
        baked_env: &[u8],
        baked_etp: &BakedEtpTable,
    ) -> Result<ContainerInstance, ContainerError> {
        let mut arena = ContainerArena::new(
            self.module.initial_memory_pages,
            self.module.rodata_end,
            &self.module.limits,
            &self.module.globals,
            &self.module.data,
            baked_env,
            baked_etp.as_bytes(),
        )?;

        let mut host = ContainerHostCtx::new(self.module.meta, std::ptr::null_mut());

        if let Some(start_fn) = self.module.start_func {
            let mut fuel = self.module.limits.max_fuel;
            self.exec_raw(&mut arena, &mut host, start_fn, &[], &mut fuel)?;
        }

        let mut fuel = 100_000;
        let arena_ptr = self
            .exec_raw(
                &mut arena,
                &mut host,
                self.module.export_arena_ptr,
                &[],
                &mut fuel,
            )?
            .unwrap_or(0) as u32 as usize;
        let mut fuel = 100_000;
        let arena_len = self
            .exec_raw(
                &mut arena,
                &mut host,
                self.module.export_arena_len,
                &[],
                &mut fuel,
            )?
            .unwrap_or(0) as u32 as usize;

        let min_req = self.module.meta.min_arena_bytes();
        if arena_len < min_req {
            return Err(ContainerError::Validation(format!(
                "velda_arena_len ({arena_len}) is smaller than required minimum {min_req}"
            )));
        }
        let end = arena_ptr.checked_add(arena_len).ok_or_else(|| {
            ContainerError::Validation("velda_arena_ptr + velda_arena_len overflow".into())
        })?;
        if end > arena.module_linear_len {
            return Err(ContainerError::Validation(format!(
                "guest arena [{arena_ptr}..{end}) exceeds module linear memory {}",
                arena.module_linear_len
            )));
        }
        if (arena_ptr as u32) < self.module.rodata_end {
            return Err(ContainerError::Validation(format!(
                "guest arena_ptr ({arena_ptr}) overlaps read-only rodata [0..{})",
                self.module.rodata_end
            )));
        }

        let header_off = CTX_HEADER_LEN + META_SCRATCH_LEN;
        let body_off = header_off + self.module.meta.header_max_bytes as usize;
        let mut_log_off = body_off + self.module.meta.body_max_bytes as usize;
        let mut_log_cap = arena_len.saturating_sub(mut_log_off);
        if mut_log_cap < MIN_MUT_LOG_LEN {
            return Err(ContainerError::Validation(format!(
                "guest mutation log capacity {mut_log_cap} < {MIN_MUT_LOG_LEN}"
            )));
        }

        arena.clear_dirty_tracking();

        Ok(ContainerInstance {
            arena,
            arena_ptr,
            arena_len,
            header_off,
            body_off,
            mut_log_off,
            mut_log_cap,
            etp_binding_count: baked_etp.count(),
            prev_meta_len: 0,
            prev_header_len: 0,
            prev_body_len: 0,
            prev_mut_len: 0,
            prev_log_len: 0,
        })
    }

    pub fn exec_raw(
        &self,
        arena: &mut ContainerArena,
        host: &mut ContainerHostCtx,
        func_idx: u32,
        args: &[u64],
        fuel: &mut u64,
    ) -> Result<Option<u64>, ContainerTrap> {
        #[cfg(target_arch = "x86_64")]
        if let Some(ref nm) = self.native {
            return nm.execute(&self.module, arena, host, func_idx, args, fuel);
        }
        execute_vm(&self.module, arena, host, func_idx, args, fuel)
    }

    pub fn exec_raw_vm(
        &self,
        arena: &mut ContainerArena,
        host: &mut ContainerHostCtx,
        func_idx: u32,
        args: &[u64],
        fuel: &mut u64,
    ) -> Result<Option<u64>, ContainerTrap> {
        execute_vm(&self.module, arena, host, func_idx, args, fuel)
    }
}

pub struct ContainerInstance {
    pub arena: ContainerArena,
    pub arena_ptr: usize,
    pub arena_len: usize,
    header_off: usize,
    body_off: usize,
    mut_log_off: usize,
    mut_log_cap: usize,
    etp_binding_count: u16,
    prev_meta_len: usize,
    prev_header_len: usize,
    prev_body_len: usize,
    prev_mut_len: usize,
    prev_log_len: usize,
}

#[derive(Debug)]
pub struct ContainerOutcome {
    pub action: Action,
    pub telemetry: ContainerTelemetry,
    pub logs: Vec<String>,
}

pub enum SliceStart {
    Yielded(ContainerSliceRun),
    PendingEtp(ContainerSliceRun, PendingEtpCall),
    Done(Box<ContainerOutcome>),
}

#[derive(Debug)]
pub enum SliceStep {
    Yielded { yields: u32 },
    PendingEtp(PendingEtpCall),
    Done(Box<ContainerOutcome>),
}

enum SliceEngineState {
    #[cfg(target_arch = "x86_64")]
    Native(Box<NativeSliceState>),
    Vm(Box<VmSliceState>),
}

pub struct ContainerSliceRun {
    engine: SliceEngineState,
    t0: velda_core::clock::FastTimestamp,
    fuel_limit: u64,
    yields: u32,
    host_calls: u32,
    header_reads: u32,
    header_writes: u32,
    etp_calls: u32,
    max_etp_calls: u32,
    pending_out: Option<(u32, u32)>,
}

// SAFETY: `ContainerSliceRun` is uniquely owned alongside its `ContainerInstance`, and `host_ctx`
// is cleared to null before returning `Yielded`, so no transient stack borrow crosses await points.
unsafe impl Send for ContainerSliceRun {}

pub struct RequestInput<'a> {
    pub state: &'a RequestState,
    pub phase: u32,
    pub method: HttpMethod,
    pub status: u16,
    pub path: &'a [u8],
    pub query: &'a [u8],
    pub client_ip: &'a [u8],
    pub fail_mode: ContainerFailMode,
    pub fuel_limit: u64,
    pub need_start_ns: bool,
    pub emit_log_store: bool,
    pub capture_logs: bool,
}

#[inline(always)]
fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

#[inline(always)]
fn get_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline(always)]
fn get_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[cold]
#[inline(never)]
fn fail_action(fail_mode: ContainerFailMode, phase: u32) -> Action {
    if phase == PHASE_POST_RESPONSE || fail_mode == ContainerFailMode::FailOpen {
        Action::Continue
    } else {
        Action::Respond(L7Response::from_bytes(
            StatusCode::INTERNAL_SERVER_ERROR,
            Bytes::from_static(b"Container Plugin Execution Error"),
        ))
    }
}

#[inline(never)]
fn encode_flat_header_table(headers: &HeaderWorkspace, dst: &mut [u8]) -> Option<usize> {
    let count = headers.len();
    let tags = headers.tags_raw();
    let tags_aligned = (count + 3) & !3;
    let entries_off = 8 + tags_aligned;
    let pool_off = entries_off + count * 12;
    if pool_off > dst.len() {
        return None;
    }

    put_u32(dst, 0, count as u32);
    put_u32(dst, 4, pool_off as u32);
    dst[8..8 + count].copy_from_slice(&tags[..count]);
    if tags_aligned > count {
        dst[8 + count..8 + tags_aligned].fill(0);
    }

    let mut cursor = pool_off;
    for (idx, (name, value)) in headers.iter().enumerate() {
        let nb = name.as_str().as_bytes();
        let vb = value.as_bytes();
        let needed = nb.len() + vb.len();
        if cursor + needed > dst.len()
            || nb.len() > u16::MAX as usize
            || vb.len() > u16::MAX as usize
        {
            return None;
        }
        let n_off = cursor as u32;
        dst[cursor..cursor + nb.len()].copy_from_slice(nb);
        cursor += nb.len();
        let v_off = cursor as u32;
        dst[cursor..cursor + vb.len()].copy_from_slice(vb);
        cursor += vb.len();

        let e_off = entries_off + idx * 12;
        put_u32(dst, e_off, n_off);
        put_u32(dst, e_off + 4, v_off);
        dst[e_off + 8..e_off + 10].copy_from_slice(&(nb.len() as u16).to_le_bytes());
        dst[e_off + 10..e_off + 12].copy_from_slice(&(vb.len() as u16).to_le_bytes());
    }
    Some(cursor)
}

#[cold]
#[inline(never)]
fn flush_container_logs(
    raw_log: &[u8],
    start_ns: u64,
    request_id: u128,
    truncated: bool,
    emit_log_store: bool,
    capture_logs: bool,
) -> Vec<String> {
    let ts_ms = start_ns / 1_000_000;
    if emit_log_store {
        let store = velda_observability::global_container_log_store();
        if store.has_subscribers() {
            store.emit(ts_ms, request_id, raw_log, truncated);
        }
    }
    if capture_logs {
        velda_observability::format_container_log_lines(ts_ms, request_id, raw_log)
    } else {
        Vec::new()
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn apply_mutation_log(
    log: &[u8],
    meta: VeldaMeta,
    phase: u32,
    action_code: i32,
    headers: &mut HeaderWorkspace,
    body: &mut Body,
    mut out_status: Option<&mut StatusCode>,
) -> Action {
    let mut respond_status: Option<StatusCode> = None;
    let mut respond_body: Option<Bytes> = None;
    let mut respond_json = false;
    let mut reject_status: Option<StatusCode> = None;
    let mut reject_msg: Option<Bytes> = None;

    let mut cur = 0usize;
    while cur < log.len() {
        let op = log[cur];
        cur += 1;
        match op {
            OP_HEADER_SET => {
                if cur + 4 > log.len() {
                    break;
                }
                let klen = get_u16(log, cur) as usize;
                let vlen = get_u16(log, cur + 2) as usize;
                cur += 4;
                if cur + klen + vlen > log.len() {
                    break;
                }
                let k_bytes = &log[cur..cur + klen];
                let v_bytes = &log[cur + klen..cur + klen + vlen];
                cur += klen + vlen;
                if meta.header_mode.is_mut()
                    && let (Ok(name), Ok(val)) = (
                        HeaderName::from_bytes(k_bytes),
                        HeaderValue::from_bytes(v_bytes),
                    )
                {
                    headers.insert(name, val);
                }
            }
            OP_HEADER_DEL => {
                if cur + 2 > log.len() {
                    break;
                }
                let klen = get_u16(log, cur) as usize;
                cur += 2;
                if cur + klen > log.len() {
                    break;
                }
                let k_bytes = &log[cur..cur + klen];
                cur += klen;
                if meta.header_mode.is_mut()
                    && let Ok(name) = HeaderName::from_bytes(k_bytes)
                {
                    headers.remove(&name);
                }
            }
            OP_BODY_SET => {
                if cur + 4 > log.len() {
                    break;
                }
                let blen = get_u32(log, cur) as usize;
                cur += 4;
                if cur + blen > log.len() {
                    break;
                }
                let b_bytes = &log[cur..cur + blen];
                cur += blen;
                if meta.body_mode.is_mut() {
                    *body = Body::from_bytes(Bytes::copy_from_slice(b_bytes));
                }
            }
            OP_RESPOND => {
                if cur + 6 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                let blen = get_u32(log, cur + 2) as usize;
                cur += 6;
                if cur + blen > log.len() {
                    break;
                }
                let b_bytes = &log[cur..cur + blen];
                cur += blen;
                if let Ok(st) = StatusCode::from_u16(code) {
                    respond_status = Some(st);
                    respond_body = Some(Bytes::copy_from_slice(b_bytes));
                    respond_json = true;
                }
            }
            OP_REJECT => {
                if cur + 6 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                let mlen = get_u32(log, cur + 2) as usize;
                cur += 6;
                if cur + mlen > log.len() {
                    break;
                }
                let m_bytes = &log[cur..cur + mlen];
                cur += mlen;
                if let Ok(st) = StatusCode::from_u16(code) {
                    reject_status = Some(st);
                    reject_msg = Some(Bytes::copy_from_slice(m_bytes));
                }
            }
            OP_SET_STATUS => {
                if cur + 2 > log.len() {
                    break;
                }
                let code = get_u16(log, cur);
                cur += 2;
                if phase == PHASE_POST_RESPONSE
                    && let Some(st_ref) = out_status.as_deref_mut()
                    && let Ok(st) = StatusCode::from_u16(code)
                {
                    *st_ref = st;
                }
            }
            _ => break,
        }
    }

    match action_code {
        ACTION_CONTINUE => Action::Continue,
        ACTION_RESPOND if phase != PHASE_POST_RESPONSE => {
            let st = respond_status.unwrap_or(StatusCode::OK);
            let b = respond_body.unwrap_or_default();
            let mut resp = L7Response::from_bytes(st, b);
            if respond_json {
                resp.headers.insert(
                    HeaderName::from_static("content-type"),
                    HeaderValue::from_static("application/json"),
                );
            }
            Action::Respond(resp)
        }
        ACTION_REJECT if phase != PHASE_POST_RESPONSE => {
            let st = reject_status.unwrap_or(StatusCode::FORBIDDEN);
            let b = reject_msg.unwrap_or_else(|| Bytes::from_static(b"Forbidden"));
            Action::Respond(L7Response::from_bytes(st, b))
        }
        _ => Action::Continue,
    }
}

impl ContainerInstance {
    #[allow(clippy::too_many_arguments)]
    pub fn execute_http(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> ContainerOutcome {
        let meta = image.module.meta;
        let linear_bytes = self.arena.linear_len;
        let rodata_bytes = image.module.total_rodata_bytes;
        let fuel_limit = input.fuel_limit.min(image.module.limits.max_fuel);

        if meta.body_mode.is_clone() && body.len() > meta.body_max_bytes as usize {
            return ContainerOutcome {
                action: if input.phase == PHASE_POST_RESPONSE {
                    Action::Continue
                } else {
                    Action::Respond(L7Response::from_bytes(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        Bytes::from_static(b"Payload Too Large"),
                    ))
                },
                telemetry: ContainerTelemetry {
                    fuel_limit,
                    linear_memory_bytes: linear_bytes,
                    rodata_bytes,
                    trap: Some(ContainerTrap::HostTrap { code: 413 }),
                    ..Default::default()
                },
                logs: Vec::new(),
            };
        }

        self.arena.clear_dirty_tracking();
        let arena_ptr = self.arena_ptr;
        let arena_len = self.arena_len;
        let header_off = self.header_off;
        let body_off = self.body_off;
        let mut_log_off = self.mut_log_off;
        let mut_log_cap = self.mut_log_cap;
        let log_buf_off = self.arena.log_buf_off;
        let log_buf_cap = self.arena.log_buf_cap;
        let env_buf_off = self.arena.env_buf_off;
        let env_buf_len = self.arena.env_buf_len;
        let etp_buf_off = self.arena.etp_buf_off;
        let etp_buf_len = self.arena.etp_buf_len;

        let mut hdr_overflow = false;
        {
            let mem = self.arena.linear_mem_mut();
            if self.prev_log_len > 0 && log_buf_cap > 0 {
                let clear_len = self.prev_log_len.min(log_buf_cap);
                mem[log_buf_off..log_buf_off + clear_len].fill(0);
                self.prev_log_len = 0;
            }
            let arena_slice = &mut mem[arena_ptr..arena_ptr + arena_len];

            let mut m_cur = CTX_HEADER_LEN;
            let m_limit = CTX_HEADER_LEN + META_SCRATCH_LEN;
            let path_len = input.path.len().min(m_limit - m_cur);
            let path_off = m_cur;
            arena_slice[path_off..path_off + path_len].copy_from_slice(&input.path[..path_len]);
            m_cur += path_len;

            let query_len = input.query.len().min(m_limit - m_cur);
            let query_off = m_cur;
            arena_slice[query_off..query_off + query_len]
                .copy_from_slice(&input.query[..query_len]);
            m_cur += query_len;

            let ip_len = input.client_ip.len().min(m_limit - m_cur);
            let ip_off = m_cur;
            arena_slice[ip_off..ip_off + ip_len].copy_from_slice(&input.client_ip[..ip_len]);
            m_cur += ip_len;

            let curr_meta_len = m_cur - CTX_HEADER_LEN;
            if curr_meta_len < self.prev_meta_len {
                arena_slice[CTX_HEADER_LEN + curr_meta_len..CTX_HEADER_LEN + self.prev_meta_len]
                    .fill(0);
            }
            self.prev_meta_len = curr_meta_len;

            let curr_header_len = if meta.header_mode.is_clone() {
                let hdr_slice =
                    &mut arena_slice[header_off..header_off + meta.header_max_bytes as usize];
                match encode_flat_header_table(headers, hdr_slice) {
                    Some(written) => {
                        if written < self.prev_header_len {
                            hdr_slice[written..self.prev_header_len].fill(0);
                        }
                        self.prev_header_len = written;
                        written
                    }
                    None => {
                        hdr_overflow = true;
                        0
                    }
                }
            } else {
                0
            };

            let curr_body_len = if !hdr_overflow && meta.body_mode.is_clone() {
                let b_slice = body.as_slice();
                let dst = &mut arena_slice[body_off..body_off + meta.body_max_bytes as usize];
                dst[..b_slice.len()].copy_from_slice(b_slice);
                if b_slice.len() < self.prev_body_len {
                    dst[b_slice.len()..self.prev_body_len].fill(0);
                }
                self.prev_body_len = b_slice.len();
                b_slice.len()
            } else {
                0
            };

            if self.prev_mut_len > 0 {
                let clear_len = self.prev_mut_len.min(mut_log_cap);
                arena_slice[mut_log_off..mut_log_off + clear_len].fill(0);
                self.prev_mut_len = 0;
            }

            put_u32(arena_slice, 0, input.phase);
            put_u32(arena_slice, 4, input.method as u32);
            put_u32(arena_slice, 8, input.status as u32);
            put_u32(arena_slice, 12, (arena_ptr + path_off) as u32);
            put_u32(arena_slice, 16, path_len as u32);
            put_u32(arena_slice, 20, (arena_ptr + query_off) as u32);
            put_u32(arena_slice, 24, query_len as u32);
            put_u32(arena_slice, 28, (arena_ptr + ip_off) as u32);
            put_u32(arena_slice, 32, ip_len as u32);
            put_u32(
                arena_slice,
                36,
                if meta.header_mode.is_clone() {
                    (arena_ptr + header_off) as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 40, curr_header_len as u32);
            put_u32(
                arena_slice,
                44,
                if meta.body_mode.is_clone() {
                    (arena_ptr + body_off) as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 48, curr_body_len as u32);
            put_u32(arena_slice, 52, (arena_ptr + mut_log_off) as u32);
            put_u32(arena_slice, 56, mut_log_cap as u32);
            put_u32(arena_slice, 60, 0);
            put_u32(
                arena_slice,
                64,
                if log_buf_cap > 0 {
                    log_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 68, log_buf_cap as u32);
            put_u32(arena_slice, 72, 0);
            put_u32(arena_slice, 76, 0);
            put_u32(
                arena_slice,
                80,
                if env_buf_len > 0 {
                    env_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 84, env_buf_len as u32);
            put_u32(
                arena_slice,
                88,
                if etp_buf_len > 0 {
                    etp_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 92, etp_buf_len as u32);
        }

        if hdr_overflow {
            return ContainerOutcome {
                action: if input.phase == PHASE_POST_RESPONSE {
                    Action::Continue
                } else {
                    Action::Respond(L7Response::from_bytes(
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        Bytes::from_static(b"Request Header Fields Too Large"),
                    ))
                },
                telemetry: ContainerTelemetry {
                    fuel_limit,
                    linear_memory_bytes: linear_bytes,
                    rodata_bytes,
                    trap: Some(ContainerTrap::HostTrap { code: 431 }),
                    ..Default::default()
                },
                logs: Vec::new(),
            };
        }

        let mut fuel_rem = fuel_limit;
        let mut host = ContainerHostCtx::new(meta, headers as *mut HeaderWorkspace);

        let t0 = velda_core::clock::fast_now();
        let call_res = image.exec_raw(
            &mut self.arena,
            &mut host,
            image.module.export_handle,
            &[arena_ptr as u64],
            &mut fuel_rem,
        );
        let duration_ns = velda_core::clock::fast_elapsed_ns(t0);

        let fuel_used = fuel_limit.saturating_sub(fuel_rem);
        let dirty_pages = self.arena.dirty_page_count();

        let (written_log, log_truncated) = if log_buf_cap > 0 {
            let mem = self.arena.linear_mem();
            let arena_slice = &mem[arena_ptr..arena_ptr + arena_len];
            let written = (get_u32(arena_slice, 72) as usize).min(log_buf_cap);
            let truncated = (get_u32(arena_slice, 76) & 1) != 0;
            self.prev_log_len = written;
            (written, truncated)
        } else {
            (0, false)
        };

        let start_ns = if written_log > 0 || input.need_start_ns {
            velda_core::clock::fast_to_unix_nanos(t0)
        } else {
            0
        };

        let logs = if written_log > 0 {
            let raw_log = &self.arena.linear_mem()[log_buf_off..log_buf_off + written_log];
            flush_container_logs(
                raw_log,
                start_ns,
                input.state.request_id,
                log_truncated,
                input.emit_log_store,
                input.capture_logs,
            )
        } else {
            Vec::new()
        };
        let log_bytes = written_log as u32;

        let mut telemetry = ContainerTelemetry {
            start_ns,
            duration_ns,
            fuel_used,
            fuel_limit,
            host_calls: host.host_calls,
            header_reads: host.header_reads,
            header_writes: host.header_writes,
            etp_calls: host.etp_calls,
            dirty_pages,
            linear_memory_bytes: linear_bytes,
            rodata_bytes,
            log_bytes,
            log_truncated,
            trap: None,
        };

        let action_code = match call_res {
            Ok(val) => val.unwrap_or(0) as u32 as i32,
            Err(trap) => {
                telemetry.trap = Some(trap);
                self.arena.reset_after_trap();
                self.prev_meta_len = 0;
                self.prev_header_len = 0;
                self.prev_body_len = 0;
                self.prev_mut_len = 0;
                self.prev_log_len = 0;
                return ContainerOutcome {
                    action: fail_action(input.fail_mode, input.phase),
                    telemetry,
                    logs,
                };
            }
        };

        let arena_slice = &self.arena.linear_mem()[arena_ptr..arena_ptr + arena_len];
        let mut_len = (get_u32(arena_slice, 60) as usize).min(mut_log_cap);
        self.prev_mut_len = mut_len;

        let action = if mut_len == 0 && action_code == ACTION_CONTINUE {
            Action::Continue
        } else {
            apply_mutation_log(
                &arena_slice[mut_log_off..mut_log_off + mut_len],
                meta,
                input.phase,
                action_code,
                headers,
                body,
                out_status,
            )
        };

        ContainerOutcome {
            action,
            telemetry,
            logs,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_http_slice(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        slice_fuel: u64,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStart {
        let meta = image.module.meta;
        let fuel_limit = input.fuel_limit.min(image.module.limits.max_fuel);
        let rodata_bytes = image.module.total_rodata_bytes;
        let linear_bytes = self.arena.linear_len;

        if meta.body_mode.is_clone() && body.len() > meta.body_max_bytes as usize {
            return SliceStart::Done(Box::new(ContainerOutcome {
                action: if input.phase == PHASE_POST_RESPONSE {
                    Action::Continue
                } else {
                    Action::Respond(L7Response::from_bytes(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        Bytes::from_static(b"Payload Too Large"),
                    ))
                },
                telemetry: ContainerTelemetry {
                    fuel_limit,
                    linear_memory_bytes: linear_bytes,
                    rodata_bytes,
                    trap: Some(ContainerTrap::HostTrap { code: 413 }),
                    ..Default::default()
                },
                logs: Vec::new(),
            }));
        }

        self.arena.clear_dirty_tracking();
        let arena_ptr = self.arena_ptr;
        let arena_len = self.arena_len;
        let header_off = self.header_off;
        let body_off = self.body_off;
        let mut_log_off = self.mut_log_off;
        let mut_log_cap = self.mut_log_cap;
        let log_buf_off = self.arena.log_buf_off;
        let log_buf_cap = self.arena.log_buf_cap;
        let env_buf_off = self.arena.env_buf_off;
        let env_buf_len = self.arena.env_buf_len;
        let etp_buf_off = self.arena.etp_buf_off;
        let etp_buf_len = self.arena.etp_buf_len;

        let mut hdr_overflow = false;
        {
            let mem = self.arena.linear_mem_mut();
            if self.prev_log_len > 0 && log_buf_cap > 0 {
                let clear_len = self.prev_log_len.min(log_buf_cap);
                mem[log_buf_off..log_buf_off + clear_len].fill(0);
                self.prev_log_len = 0;
            }
            let arena_slice = &mut mem[arena_ptr..arena_ptr + arena_len];

            let mut m_cur = CTX_HEADER_LEN;
            let m_limit = CTX_HEADER_LEN + META_SCRATCH_LEN;
            let path_off = m_cur;
            let path_len = input.path.len().min(m_limit - m_cur);
            arena_slice[m_cur..m_cur + path_len].copy_from_slice(&input.path[..path_len]);
            m_cur += path_len;
            let query_off = m_cur;
            let query_len = input.query.len().min(m_limit - m_cur);
            arena_slice[m_cur..m_cur + query_len].copy_from_slice(&input.query[..query_len]);
            m_cur += query_len;
            let ip_off = m_cur;
            let ip_len = input.client_ip.len().min(m_limit - m_cur);
            arena_slice[m_cur..m_cur + ip_len].copy_from_slice(&input.client_ip[..ip_len]);
            m_cur += ip_len;

            let curr_meta_len = m_cur - CTX_HEADER_LEN;
            if curr_meta_len < self.prev_meta_len {
                arena_slice[CTX_HEADER_LEN + curr_meta_len..CTX_HEADER_LEN + self.prev_meta_len]
                    .fill(0);
            }
            self.prev_meta_len = curr_meta_len;

            let curr_header_len = if meta.header_mode.is_clone() {
                let hdr_slice =
                    &mut arena_slice[header_off..header_off + meta.header_max_bytes as usize];
                match encode_flat_header_table(headers, hdr_slice) {
                    Some(written) => {
                        if written < self.prev_header_len {
                            hdr_slice[written..self.prev_header_len].fill(0);
                        }
                        self.prev_header_len = written;
                        written
                    }
                    None => {
                        hdr_overflow = true;
                        0
                    }
                }
            } else {
                0
            };

            let curr_body_len = if !hdr_overflow && meta.body_mode.is_clone() {
                let b_slice = body.as_slice();
                let dst = &mut arena_slice[body_off..body_off + meta.body_max_bytes as usize];
                dst[..b_slice.len()].copy_from_slice(b_slice);
                if b_slice.len() < self.prev_body_len {
                    dst[b_slice.len()..self.prev_body_len].fill(0);
                }
                self.prev_body_len = b_slice.len();
                b_slice.len()
            } else {
                0
            };

            if self.prev_mut_len > 0 {
                let clear_len = self.prev_mut_len.min(mut_log_cap);
                arena_slice[mut_log_off..mut_log_off + clear_len].fill(0);
                self.prev_mut_len = 0;
            }

            put_u32(arena_slice, 0, input.phase);
            put_u32(arena_slice, 4, input.method as u32);
            put_u32(arena_slice, 8, input.status as u32);
            put_u32(arena_slice, 12, (arena_ptr + path_off) as u32);
            put_u32(arena_slice, 16, path_len as u32);
            put_u32(arena_slice, 20, (arena_ptr + query_off) as u32);
            put_u32(arena_slice, 24, query_len as u32);
            put_u32(arena_slice, 28, (arena_ptr + ip_off) as u32);
            put_u32(arena_slice, 32, ip_len as u32);
            put_u32(
                arena_slice,
                36,
                if meta.header_mode.is_clone() {
                    (arena_ptr + header_off) as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 40, curr_header_len as u32);
            put_u32(
                arena_slice,
                44,
                if meta.body_mode.is_clone() {
                    (arena_ptr + body_off) as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 48, curr_body_len as u32);
            put_u32(arena_slice, 52, (arena_ptr + mut_log_off) as u32);
            put_u32(arena_slice, 56, mut_log_cap as u32);
            put_u32(arena_slice, 60, 0);
            put_u32(
                arena_slice,
                64,
                if log_buf_cap > 0 {
                    log_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 68, log_buf_cap as u32);
            put_u32(arena_slice, 72, 0);
            put_u32(arena_slice, 76, 0);
            put_u32(
                arena_slice,
                80,
                if env_buf_len > 0 {
                    env_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 84, env_buf_len as u32);
            put_u32(
                arena_slice,
                88,
                if etp_buf_len > 0 {
                    etp_buf_off as u32
                } else {
                    0
                },
            );
            put_u32(arena_slice, 92, etp_buf_len as u32);
        }

        if hdr_overflow {
            return SliceStart::Done(Box::new(ContainerOutcome {
                action: if input.phase == PHASE_POST_RESPONSE {
                    Action::Continue
                } else {
                    Action::Respond(L7Response::from_bytes(
                        StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                        Bytes::from_static(b"Request Header Fields Too Large"),
                    ))
                },
                telemetry: ContainerTelemetry {
                    fuel_limit,
                    linear_memory_bytes: linear_bytes,
                    rodata_bytes,
                    trap: Some(ContainerTrap::HostTrap { code: 431 }),
                    ..Default::default()
                },
                logs: Vec::new(),
            }));
        }

        let t0 = velda_core::clock::fast_now();
        let max_etp_calls = image.module.limits.max_etp_calls;
        let mut host = ContainerHostCtx::with_etp(
            meta,
            headers as *mut HeaderWorkspace,
            0,
            max_etp_calls,
            self.etp_binding_count,
        );

        #[cfg(target_arch = "x86_64")]
        if let Some(ref nm) = image.native {
            return match nm.start_slice(
                &image.module,
                &mut self.arena,
                &mut host,
                image.module.export_handle,
                &[arena_ptr as u64],
                fuel_limit,
                slice_fuel,
            ) {
                Ok((st, SliceExecResult::Yielded)) => SliceStart::Yielded(ContainerSliceRun {
                    engine: SliceEngineState::Native(Box::new(st)),
                    t0,
                    fuel_limit,
                    yields: 1,
                    host_calls: host.host_calls,
                    header_reads: host.header_reads,
                    header_writes: host.header_writes,
                    etp_calls: host.etp_calls,
                    max_etp_calls,
                    pending_out: None,
                }),
                Ok((st, SliceExecResult::PendingEtp)) => {
                    let call = host.pending_etp.take().expect("pending_etp populated");
                    let pending_out = Some((call.out_ptr, call.out_cap));
                    SliceStart::PendingEtp(
                        ContainerSliceRun {
                            engine: SliceEngineState::Native(Box::new(st)),
                            t0,
                            fuel_limit,
                            yields: 1,
                            host_calls: host.host_calls,
                            header_reads: host.header_reads,
                            header_writes: host.header_writes,
                            etp_calls: host.etp_calls,
                            max_etp_calls,
                            pending_out,
                        },
                        call,
                    )
                }
                Ok((st, SliceExecResult::Done(val))) => {
                    SliceStart::Done(Box::new(self.finish_http_slice(
                        image,
                        input,
                        t0,
                        fuel_limit,
                        st.remaining_fuel(),
                        host.host_calls,
                        host.header_reads,
                        host.header_writes,
                        host.etp_calls,
                        Ok(val),
                        headers,
                        body,
                        out_status,
                    )))
                }
                Err(trap) => SliceStart::Done(Box::new(self.finish_http_slice(
                    image,
                    input,
                    t0,
                    fuel_limit,
                    0,
                    host.host_calls,
                    host.header_reads,
                    host.header_writes,
                    host.etp_calls,
                    Err(trap),
                    headers,
                    body,
                    out_status,
                ))),
            };
        }

        match start_vm_slice(
            &image.module,
            &mut self.arena,
            &mut host,
            image.module.export_handle,
            &[arena_ptr as u64],
            fuel_limit,
            slice_fuel,
        ) {
            Ok((st, VmSliceResult::Yielded)) => SliceStart::Yielded(ContainerSliceRun {
                engine: SliceEngineState::Vm(Box::new(st)),
                t0,
                fuel_limit,
                yields: 1,
                host_calls: host.host_calls,
                header_reads: host.header_reads,
                header_writes: host.header_writes,
                etp_calls: host.etp_calls,
                max_etp_calls,
                pending_out: None,
            }),
            Ok((st, VmSliceResult::PendingEtp)) => {
                let call = host.pending_etp.take().expect("pending_etp populated");
                let pending_out = Some((call.out_ptr, call.out_cap));
                SliceStart::PendingEtp(
                    ContainerSliceRun {
                        engine: SliceEngineState::Vm(Box::new(st)),
                        t0,
                        fuel_limit,
                        yields: 1,
                        host_calls: host.host_calls,
                        header_reads: host.header_reads,
                        header_writes: host.header_writes,
                        etp_calls: host.etp_calls,
                        max_etp_calls,
                        pending_out,
                    },
                    call,
                )
            }
            Ok((st, VmSliceResult::Done(val))) => {
                SliceStart::Done(Box::new(self.finish_http_slice(
                    image,
                    input,
                    t0,
                    fuel_limit,
                    st.remaining_fuel(),
                    host.host_calls,
                    host.header_reads,
                    host.header_writes,
                    host.etp_calls,
                    Ok(val),
                    headers,
                    body,
                    out_status,
                )))
            }
            Err(trap) => SliceStart::Done(Box::new(self.finish_http_slice(
                image,
                input,
                t0,
                fuel_limit,
                0,
                host.host_calls,
                host.header_reads,
                host.header_writes,
                host.etp_calls,
                Err(trap),
                headers,
                body,
                out_status,
            ))),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resume_http_slice(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        run: &mut ContainerSliceRun,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStep {
        let mut host = ContainerHostCtx::with_etp(
            image.module.meta,
            headers as *mut HeaderWorkspace,
            run.etp_calls,
            run.max_etp_calls,
            self.etp_binding_count,
        );

        enum Res {
            Yielded,
            PendingEtp,
            Done(Option<u64>),
        }

        let step_res: Result<Res, ContainerTrap> = match &mut run.engine {
            #[cfg(target_arch = "x86_64")]
            SliceEngineState::Native(st) => {
                let nm = image.native.as_ref().expect("native module present");
                nm.resume_slice(&mut self.arena, &mut host, st)
                    .map(|r| match r {
                        SliceExecResult::Yielded => Res::Yielded,
                        SliceExecResult::PendingEtp => Res::PendingEtp,
                        SliceExecResult::Done(v) => Res::Done(v),
                    })
            }
            SliceEngineState::Vm(st) => {
                resume_vm_slice(&image.module, &mut self.arena, &mut host, st).map(|r| match r {
                    VmSliceResult::Yielded => Res::Yielded,
                    VmSliceResult::PendingEtp => Res::PendingEtp,
                    VmSliceResult::Done(v) => Res::Done(v),
                })
            }
        };

        run.host_calls = run.host_calls.saturating_add(host.host_calls);
        run.header_reads = run.header_reads.saturating_add(host.header_reads);
        run.header_writes = run.header_writes.saturating_add(host.header_writes);
        run.etp_calls = host.etp_calls;

        match step_res {
            Ok(Res::Yielded) => {
                run.yields = run.yields.saturating_add(1);
                SliceStep::Yielded { yields: run.yields }
            }
            Ok(Res::PendingEtp) => {
                let call = host.pending_etp.take().expect("pending_etp populated");
                run.pending_out = Some((call.out_ptr, call.out_cap));
                run.yields = run.yields.saturating_add(1);
                SliceStep::PendingEtp(call)
            }
            Ok(Res::Done(val)) => {
                let rem = match &run.engine {
                    #[cfg(target_arch = "x86_64")]
                    SliceEngineState::Native(st) => st.remaining_fuel(),
                    SliceEngineState::Vm(st) => st.remaining_fuel(),
                };
                SliceStep::Done(Box::new(self.finish_http_slice(
                    image,
                    input,
                    run.t0,
                    run.fuel_limit,
                    rem,
                    run.host_calls,
                    run.header_reads,
                    run.header_writes,
                    run.etp_calls,
                    Ok(val),
                    headers,
                    body,
                    out_status,
                )))
            }
            Err(trap) => SliceStep::Done(Box::new(self.finish_http_slice(
                image,
                input,
                run.t0,
                run.fuel_limit,
                0,
                run.host_calls,
                run.header_reads,
                run.header_writes,
                run.etp_calls,
                Err(trap),
                headers,
                body,
                out_status,
            ))),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resume_http_slice_etp(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        run: &mut ContainerSliceRun,
        reply: Result<&[u8], i32>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> SliceStep {
        let Some((out_ptr, out_cap)) = run.pending_out.take() else {
            return SliceStep::Done(Box::new(self.finish_http_slice(
                image,
                input,
                run.t0,
                run.fuel_limit,
                0,
                run.host_calls,
                run.header_reads,
                run.header_writes,
                run.etp_calls,
                Err(ContainerTrap::HostTrap {
                    code: ETP_ERR_INTERNAL,
                }),
                headers,
                body,
                out_status,
            )));
        };

        let rv: i32 = match reply {
            Ok(bytes) => {
                if bytes.len() > out_cap as usize {
                    ETP_ERR_OUTPUT_TOO_SMALL
                } else {
                    let start = out_ptr as usize;
                    let end = start + bytes.len();
                    if end <= self.arena.writable_len {
                        self.arena.linear_mem_mut()[start..end].copy_from_slice(bytes);
                        self.arena.mark_dirty_range(start, bytes.len());
                        bytes.len() as i32
                    } else {
                        ETP_ERR_INTERNAL
                    }
                }
            }
            Err(code) => {
                if code < 0 {
                    code
                } else {
                    ETP_ERR_INTERNAL
                }
            }
        };

        match &mut run.engine {
            #[cfg(target_arch = "x86_64")]
            SliceEngineState::Native(st) => st.push_etp_return(rv),
            SliceEngineState::Vm(st) => st.push_etp_return(&mut self.arena, rv),
        }

        self.resume_http_slice(image, input, run, headers, body, out_status)
    }

    pub fn abort_http_slice(&mut self) {
        self.arena.reset_after_trap();
        self.prev_meta_len = 0;
        self.prev_header_len = 0;
        self.prev_body_len = 0;
        self.prev_mut_len = 0;
        self.prev_log_len = 0;
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_http_slice(
        &mut self,
        image: &ContainerImage,
        input: &RequestInput<'_>,
        t0: velda_core::clock::FastTimestamp,
        fuel_limit: u64,
        fuel_rem: u64,
        host_calls: u32,
        header_reads: u32,
        header_writes: u32,
        etp_calls: u32,
        call_res: Result<Option<u64>, ContainerTrap>,
        headers: &mut HeaderWorkspace,
        body: &mut Body,
        out_status: Option<&mut StatusCode>,
    ) -> ContainerOutcome {
        let duration_ns = velda_core::clock::fast_elapsed_ns(t0);
        let fuel_used = fuel_limit.saturating_sub(fuel_rem);
        let dirty_pages = self.arena.dirty_page_count();
        let arena_ptr = self.arena_ptr;
        let arena_len = self.arena_len;
        let log_buf_off = self.arena.log_buf_off;
        let log_buf_cap = self.arena.log_buf_cap;

        let (written_log, log_truncated) = if log_buf_cap > 0 {
            let mem = self.arena.linear_mem();
            let arena_slice = &mem[arena_ptr..arena_ptr + arena_len];
            let written = (get_u32(arena_slice, 72) as usize).min(log_buf_cap);
            let truncated = (get_u32(arena_slice, 76) & 1) != 0;
            self.prev_log_len = written;
            (written, truncated)
        } else {
            (0, false)
        };

        let start_ns = if written_log > 0 || input.need_start_ns {
            velda_core::clock::fast_to_unix_nanos(t0)
        } else {
            0
        };

        let logs = if written_log > 0 {
            let raw_log = &self.arena.linear_mem()[log_buf_off..log_buf_off + written_log];
            flush_container_logs(
                raw_log,
                start_ns,
                input.state.request_id,
                log_truncated,
                input.emit_log_store,
                input.capture_logs,
            )
        } else {
            Vec::new()
        };

        let mut telemetry = ContainerTelemetry {
            start_ns,
            duration_ns,
            fuel_used,
            fuel_limit,
            host_calls,
            header_reads,
            header_writes,
            etp_calls,
            dirty_pages,
            linear_memory_bytes: self.arena.linear_len,
            rodata_bytes: image.module.total_rodata_bytes,
            log_bytes: written_log as u32,
            log_truncated,
            trap: None,
        };

        let action_code = match call_res {
            Ok(val) => val.unwrap_or(0) as u32 as i32,
            Err(trap) => {
                telemetry.trap = Some(trap);
                self.abort_http_slice();
                return ContainerOutcome {
                    action: fail_action(input.fail_mode, input.phase),
                    telemetry,
                    logs,
                };
            }
        };

        let arena_slice = &self.arena.linear_mem()[arena_ptr..arena_ptr + arena_len];
        let mut_len = (get_u32(arena_slice, 60) as usize).min(self.mut_log_cap);
        self.prev_mut_len = mut_len;

        let action = if mut_len == 0 && action_code == ACTION_CONTINUE {
            Action::Continue
        } else {
            apply_mutation_log(
                &arena_slice[self.mut_log_off..self.mut_log_off + mut_len],
                image.module.meta,
                input.phase,
                action_code,
                headers,
                body,
                out_status,
            )
        };

        ContainerOutcome {
            action,
            telemetry,
            logs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{
        BodyMode, HeaderMode, VELDA_ABI_VERSION, embed_velda_meta_section, push_uleb128,
    };

    fn wasm_section(id: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![id];
        push_uleb128(&mut out, body.len());
        out.extend_from_slice(body);
        out
    }

    fn build_minimal_module(
        handle_body: &[u8],
        rodata_end: Option<u32>,
        extra_import: Option<(&str, &str)>,
    ) -> Vec<u8> {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();

        // Type section:
        // 0: () -> (i32)
        // 1: (i32) -> (i32)
        // 2: (i32, i32, i32, i32) -> (i32)
        let mut types = vec![3u8];
        types.extend_from_slice(&[0x60, 0, 1, 0x7F]);
        types.extend_from_slice(&[0x60, 1, 0x7F, 1, 0x7F]);
        types.extend_from_slice(&[0x60, 4, 0x7F, 0x7F, 0x7F, 0x7F, 1, 0x7F]);
        wasm.extend_from_slice(&wasm_section(1, &types));

        let mut func_offset = 0u32;
        if let Some((m, n)) = extra_import {
            let mut imp = vec![1u8];
            push_uleb128(&mut imp, m.len());
            imp.extend_from_slice(m.as_bytes());
            push_uleb128(&mut imp, n.len());
            imp.extend_from_slice(n.as_bytes());
            imp.push(0x00);
            imp.push(2);
            wasm.extend_from_slice(&wasm_section(2, &imp));
            func_offset = 1;
        }

        // Func section: arena_ptr(0), arena_len(0), velda_handle(1)
        wasm.extend_from_slice(&wasm_section(3, &[3, 0, 0, 1]));

        // Memory section: 1 page (64 KiB)
        wasm.extend_from_slice(&wasm_section(5, &[1, 0, 1]));

        // Global section (optional __velda_rodata_end)
        if let Some(ro_end) = rodata_end {
            let mut g = vec![1u8, 0x7F, 0x00, 0x41];
            // signed LEB128 for ro_end (small positive <= 8192)
            let mut v = ro_end as i32;
            loop {
                let mut byte = (v & 0x7F) as u8;
                v >>= 7;
                if (v == 0 && (byte & 0x40) == 0) || (v == -1 && (byte & 0x40) != 0) {
                    g.push(byte);
                    break;
                }
                byte |= 0x80;
                g.push(byte);
            }
            g.push(0x0B);
            wasm.extend_from_slice(&wasm_section(6, &g));
        }

        // Export section
        let mut exp_count = 4u8;
        if rodata_end.is_some() {
            exp_count += 1;
        }
        let mut exp = vec![exp_count];
        for (name, kind, idx) in [
            ("memory", 0x02u8, 0u32),
            ("velda_arena_ptr", 0x00, func_offset),
            ("velda_arena_len", 0x00, func_offset + 1),
            ("velda_handle", 0x00, func_offset + 2),
        ] {
            push_uleb128(&mut exp, name.len());
            exp.extend_from_slice(name.as_bytes());
            exp.push(kind);
            push_uleb128(&mut exp, idx as usize);
        }
        if rodata_end.is_some() {
            let name = "__velda_rodata_end";
            push_uleb128(&mut exp, name.len());
            exp.extend_from_slice(name.as_bytes());
            exp.push(0x03);
            exp.push(0);
        }
        wasm.extend_from_slice(&wasm_section(7, &exp));

        // Code section:
        // arena_ptr -> i32.const 4096 (0x80 0x20)
        // arena_len -> i32.const 16384 (0x80 0x80 0x01)
        let f_ptr = [0u8, 0x41, 0x80, 0x20, 0x0B];
        let f_len = [0u8, 0x41, 0x80, 0x80, 0x01, 0x0B];
        let mut code = vec![3u8];
        for f in [f_ptr.as_slice(), f_len.as_slice(), handle_body] {
            push_uleb128(&mut code, f.len());
            code.extend_from_slice(f);
        }
        wasm.extend_from_slice(&wasm_section(10, &code));

        // Active data segment at offset 16: b"x-test"
        let mut data = vec![1u8, 0, 0x41, 16, 0x0B, 6];
        data.extend_from_slice(b"x-test");
        wasm.extend_from_slice(&wasm_section(11, &data));

        let meta = VeldaMeta {
            abi_version: VELDA_ABI_VERSION,
            header_mode: HeaderMode::RefMut,
            body_mode: BodyMode::None,
            header_max_bytes: 0,
            body_max_bytes: 0,
        };
        embed_velda_meta_section(&wasm, &meta).unwrap()
    }

    #[test]
    fn vm_vs_native_arithmetic_and_loop() {
        // Sum 1..=100 in a loop -> returns 5050
        // locals: 2 i32 (local 1 = i, local 2 = acc)
        // i = 100; acc = 0; loop { acc += i; i -= 1; br_if 0 (i > 0) }; acc
        let body: &[u8] = &[
            1, 2, 0x7F, // 2 i32 locals (idx 1, 2)
            0x41, 0xE4, 0x00, // i32.const 100
            0x21, 1, // local.set 1
            0x03, 0x40, // loop
            0x20, 2, // local.get 2
            0x20, 1,    // local.get 1
            0x6A, // i32.add
            0x21, 2, // local.set 2
            0x20, 1, // local.get 1
            0x41, 1,    // i32.const 1
            0x6B, // i32.sub
            0x22, 1, // local.tee 1
            0x0D, 0,    // br_if 0
            0x0B, // end loop
            0x20, 2,    // local.get 2
            0x0B, // end func
        ];
        let wasm = build_minimal_module(body, Some(4096), None);
        let img = ContainerImage::from_wasm(&wasm, ContainerLimits::default()).unwrap();

        let mut inst_native = img.instantiate().unwrap();
        let mut inst_vm = img.instantiate().unwrap();
        let mut host_n = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());
        let mut host_v = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());

        let mut fuel_n = 100_000u64;
        let mut fuel_v = 100_000u64;
        let res_n = img
            .exec_raw(
                &mut inst_native.arena,
                &mut host_n,
                img.module.export_handle,
                &[4096],
                &mut fuel_n,
            )
            .unwrap();
        let res_v = img
            .exec_raw_vm(
                &mut inst_vm.arena,
                &mut host_v,
                img.module.export_handle,
                &[4096],
                &mut fuel_v,
            )
            .unwrap();

        assert_eq!(res_n, Some(5050));
        assert_eq!(res_v, Some(5050));
        assert_eq!(fuel_n, fuel_v);
    }

    #[test]
    fn trap_rodata_write_and_oob_and_fuel() {
        // 1. Attempt write to rodata address 16 (< rodata_end 4096)
        let ro_body: &[u8] = &[
            0, // 0 locals
            0x41, 16, // addr 16
            0x41, 42, // val 42
            0x36, 2, 0, // i32.store
            0x41, 0, // return 0
            0x0B,
        ];
        let wasm_ro = build_minimal_module(ro_body, Some(4096), None);
        let img_ro = ContainerImage::from_wasm(&wasm_ro, ContainerLimits::default()).unwrap();
        let mut inst = img_ro.instantiate().unwrap();
        let mut host = ContainerHostCtx::new(img_ro.meta(), std::ptr::null_mut());
        let mut fuel = 10_000;
        let err_n = img_ro
            .exec_raw(
                &mut inst.arena,
                &mut host,
                img_ro.module.export_handle,
                &[4096],
                &mut fuel,
            )
            .unwrap_err();
        assert!(matches!(
            err_n,
            ContainerTrap::ReadOnlyMemoryWrite {
                addr: 16,
                rodata_end: 4096,
                ..
            }
        ));
        let mut fuel_v = 10_000;
        let err_v = img_ro
            .exec_raw_vm(
                &mut inst.arena,
                &mut host,
                img_ro.module.export_handle,
                &[4096],
                &mut fuel_v,
            )
            .unwrap_err();
        assert_eq!(err_n, err_v);

        // 2. Infinite loop -> OutOfFuel
        let inf_body: &[u8] = &[0, 0x03, 0x40, 0x0C, 0, 0x0B, 0x41, 0, 0x0B];
        let wasm_inf = build_minimal_module(inf_body, Some(4096), None);
        let img_inf = ContainerImage::from_wasm(&wasm_inf, ContainerLimits::default()).unwrap();
        let mut inst_inf = img_inf.instantiate().unwrap();
        let mut f1 = 50;
        let e1 = img_inf
            .exec_raw(
                &mut inst_inf.arena,
                &mut host,
                img_inf.module.export_handle,
                &[4096],
                &mut f1,
            )
            .unwrap_err();
        let mut f2 = 50;
        let e2 = img_inf
            .exec_raw_vm(
                &mut inst_inf.arena,
                &mut host,
                img_inf.module.export_handle,
                &[4096],
                &mut f2,
            )
            .unwrap_err();
        assert!(matches!(e1, ContainerTrap::OutOfFuel { .. }));
        assert_eq!(e1, e2);
        assert_eq!(f1, 0);
        assert_eq!(f2, 0);

        // 3. Forbidden WASI import rejected at validate time
        let wasi_wasm = build_minimal_module(
            &[0, 0x41, 0, 0x0B],
            Some(4096),
            Some(("wasi_snapshot_preview1", "fd_write")),
        );
        let res = ContainerImage::from_wasm(&wasi_wasm, ContainerLimits::default());
        assert!(res.is_err());
    }

    #[test]
    fn hostcall_header_get_and_dirty_tracking() {
        // Calls velda::header_get(16, 6, 8192, 64) -> returns value len & writes header into linear memory
        let body: &[u8] = &[
            0, // 0 locals
            0x41, 16, // name_ptr = 16 ("x-test")
            0x41, 6, // name_len = 6
            0x41, 0x80, 0xC0, 0x00, // out_ptr = 8192
            0x41, 0xC0, 0x00, // out_cap = 64
            0x10, 0, // call import 0 (header_get)
            0x0B,
        ];
        let wasm = build_minimal_module(body, Some(4096), Some(("velda", "header_get")));
        let img = ContainerImage::from_wasm(&wasm, ContainerLimits::default()).unwrap();
        let mut inst = img.instantiate().unwrap();
        let mut headers = HeaderWorkspace::default();
        headers.insert(
            HeaderName::from_static("x-test"),
            HeaderValue::from_static("hello-velda"),
        );
        let mut host = ContainerHostCtx::new(img.meta(), &mut headers);
        let mut fuel = 10_000;
        let rv = img
            .exec_raw(
                &mut inst.arena,
                &mut host,
                img.module.export_handle,
                &[4096],
                &mut fuel,
            )
            .unwrap();
        assert_eq!(rv, Some(11));
        assert_eq!(&inst.arena.linear_mem()[8192..8192 + 11], b"hello-velda");
        assert_eq!(host.host_calls, 1);
        assert_eq!(host.header_reads, 1);
    }

    #[test]
    fn traps_div_zero_and_call_depth() {
        // Divide by zero in i32.div_s
        let div_body: &[u8] = &[0, 0x41, 10, 0x41, 0, 0x6D, 0x0B];
        let wasm_div = build_minimal_module(div_body, Some(4096), None);
        let img = ContainerImage::from_wasm(&wasm_div, ContainerLimits::default()).unwrap();
        let mut inst = img.instantiate().unwrap();
        let mut host = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());
        let mut f_n = 10_000;
        let mut f_v = 10_000;
        let en = img
            .exec_raw(
                &mut inst.arena,
                &mut host,
                img.module.export_handle,
                &[4096],
                &mut f_n,
            )
            .unwrap_err();
        let ev = img
            .exec_raw_vm(
                &mut inst.arena,
                &mut host,
                img.module.export_handle,
                &[4096],
                &mut f_v,
            )
            .unwrap_err();
        assert!(matches!(en, ContainerTrap::IntegerDivideByZero { .. }));
        assert_eq!(en, ev);

        // Infinite recursion -> CallDepthExceeded (func 2 calls itself)
        let rec_body: &[u8] = &[0, 0x20, 0, 0x10, 2, 0x0B];
        let wasm_rec = build_minimal_module(rec_body, Some(4096), None);
        let limits = ContainerLimits {
            max_call_depth: 8,
            ..ContainerLimits::default()
        };
        let img_rec = ContainerImage::from_wasm(&wasm_rec, limits).unwrap();
        let mut inst_rec = img_rec.instantiate().unwrap();
        let mut f1 = 100_000;
        let mut f2 = 100_000;
        let rn = img_rec
            .exec_raw(
                &mut inst_rec.arena,
                &mut host,
                img_rec.module.export_handle,
                &[4096],
                &mut f1,
            )
            .unwrap_err();
        let rv = img_rec
            .exec_raw_vm(
                &mut inst_rec.arena,
                &mut host,
                img_rec.module.export_handle,
                &[4096],
                &mut f2,
            )
            .unwrap_err();
        assert!(matches!(
            rn,
            ContainerTrap::CallDepthExceeded { limit: 8, .. }
        ));
        assert_eq!(rn, rv);
    }

    #[test]
    fn zero_hostcall_log_buf_and_trap_preserve() {
        // Reads log_buf_ptr from [ctx + 64], writes "ok\n" into log_buf, stores log_len = 3 at [ctx + 72], then traps with unreachable.
        let body: &[u8] = &[
            1, 1, 0x7F, // 1 i32 local (idx 1 = log_ptr)
            0x20, 0, // local.get 0 (ctx)
            0x28, 2, 64, // i32.load offset=64 (log_buf_ptr)
            0x22, 1, // local.tee 1
            0x41, 0xEF, 0x00, // i32.const 111 ('o')
            0x3A, 0, 0, // i32.store8 offset=0
            0x20, 1, 0x41, 0xEB, 0x00, 0x3A, 0, 1, // store 'k' (107) at +1
            0x20, 1, 0x41, b'\n', 0x3A, 0, 2, // store '\n' (10) at +2
            0x20, 0, 0x41, 3, 0x36, 2, 72,   // store log_len=3 at [ctx+72]
            0x00, // unreachable -> trap!
            0x0B,
        ];
        let wasm = build_minimal_module(body, Some(4096), None);
        let limits = ContainerLimits {
            max_log_bytes: 4096,
            ..ContainerLimits::default()
        };
        let img = ContainerImage::from_wasm(&wasm, limits).unwrap();
        let mut inst = img.instantiate().unwrap();
        let state = RequestState::new(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
        let mut headers = HeaderWorkspace::default();
        let mut req_body = Body::Empty;
        let input = RequestInput {
            state: &state,
            phase: PHASE_PRE_UPSTREAM,
            method: HttpMethod::Get,
            status: 0,
            path: b"/test",
            query: b"",
            client_ip: b"127.0.0.1",
            fail_mode: ContainerFailMode::FailOpen,
            fuel_limit: limits.max_fuel,
            need_start_ns: false,
            emit_log_store: false,
            capture_logs: true,
        };
        let out = inst.execute_http(&img, &input, &mut headers, &mut req_body, None);
        assert!(matches!(
            out.telemetry.trap,
            Some(ContainerTrap::Unreachable { .. })
        ));
        assert_eq!(out.telemetry.log_bytes, 3);
        assert_eq!(out.telemetry.host_calls, 0);
        assert_eq!(out.logs.len(), 1);
        assert!(out.logs[0].ends_with(" 0102030405060708090a0b0c0d0e0f10 ok"));
    }

    #[test]
    fn fuel_slice_native_and_vm() {
        // Loop 400 times accumulating sum in local 1, then return ACTION_CONTINUE (0).
        // Each iteration burns ~12 fuel -> ~4800 total fuel; with slice_fuel=500 -> >=8 yields.
        let body: &[u8] = &[
            0x01, 0x02, 0x7F, // 2 extra i32 locals: local 1 = counter, local 2 = acc
            0x41, 0x90, 0x03, 0x21, 1, // local.set 1 = 400 (sleb128: 0x90 0x03)
            0x03, 0x40, // loop
            0x20, 2, 0x20, 1, 0x6A, 0x21, 2, // acc += counter
            0x20, 1, 0x41, 0x01, 0x6B, 0x22, 1, // counter -= 1 (tee)
            0x0D, 0x00, // br_if 0
            0x0B, // end loop
            0x41, 0x00, // return ACTION_CONTINUE (0)
            0x0B,
        ];
        let wasm = build_minimal_module(body, Some(4096), None);
        let limits = ContainerLimits {
            max_fuel: 50_000,
            ..ContainerLimits::default()
        };
        let img = ContainerImage::from_wasm(&wasm, limits).unwrap();
        let mut inst = img.instantiate().unwrap();
        let state = RequestState::new(42);
        let mut headers = HeaderWorkspace::default();
        let mut req_body = Body::Empty;
        let input = RequestInput {
            state: &state,
            phase: PHASE_PRE_UPSTREAM,
            method: HttpMethod::Get,
            status: 0,
            path: b"/slice",
            query: b"",
            client_ip: b"127.0.0.1",
            fail_mode: ContainerFailMode::FailClosed,
            fuel_limit: 50_000,
            need_start_ns: false,
            emit_log_store: false,
            capture_logs: false,
        };

        // 1. Reference single-shot execution
        let ref_out = inst.execute_http(&img, &input, &mut headers, &mut req_body, None);
        assert!(ref_out.telemetry.trap.is_none());
        assert!(ref_out.telemetry.fuel_used > 2_000);

        // 2. Sliced execution on Native x86-64 (slice_fuel=500 -> multiple cooperative yields)
        let mut run =
            match inst.start_http_slice(&img, &input, 500, &mut headers, &mut req_body, None) {
                SliceStart::Yielded(r) => r,
                _ => panic!("expected first slice to yield"),
            };
        let mut total_yields = 1u32;
        let sliced_out = loop {
            match inst.resume_http_slice(&img, &input, &mut run, &mut headers, &mut req_body, None)
            {
                SliceStep::Yielded { yields } => total_yields = yields,
                SliceStep::PendingEtp(_) => panic!("unexpected etp yield"),
                SliceStep::Done(out) => break out,
            }
        };
        assert!(total_yields >= 4, "expected >=4 yields, got {total_yields}");
        assert!(sliced_out.telemetry.trap.is_none());
        assert_eq!(sliced_out.telemetry.fuel_used, ref_out.telemetry.fuel_used);

        // 3. Sliced OutOfFuel trap when total budget < required fuel
        let tight_input = RequestInput {
            fuel_limit: 1_200,
            ..input
        };
        let tight_out =
            match inst.start_http_slice(&img, &tight_input, 500, &mut headers, &mut req_body, None)
            {
                SliceStart::Done(out) => out,
                SliceStart::Yielded(mut tight_run) => loop {
                    if let SliceStep::Done(out) = inst.resume_http_slice(
                        &img,
                        &tight_input,
                        &mut tight_run,
                        &mut headers,
                        &mut req_body,
                        None,
                    ) {
                        break out;
                    }
                },
                SliceStart::PendingEtp(_, _) => panic!("unexpected etp yield"),
            };
        assert!(matches!(
            tight_out.telemetry.trap,
            Some(ContainerTrap::OutOfFuel { .. })
        ));

        // 4. Portable VM sliced execution parity
        let mut vm_host = ContainerHostCtx::new(img.meta(), std::ptr::null_mut());
        let (mut vm_st, first_step) = start_vm_slice(
            &img.module,
            &mut inst.arena,
            &mut vm_host,
            img.module.export_handle,
            &[inst.arena_ptr as u64],
            50_000,
            500,
        )
        .unwrap();
        assert!(matches!(first_step, VmSliceResult::Yielded));
        let mut vm_yields = 1u32;
        loop {
            match resume_vm_slice(&img.module, &mut inst.arena, &mut vm_host, &mut vm_st).unwrap() {
                VmSliceResult::Yielded => vm_yields += 1,
                VmSliceResult::PendingEtp => panic!("unexpected etp yield"),
                VmSliceResult::Done(rv) => {
                    assert_eq!(rv, Some(0));
                    break;
                }
            }
        }
        assert!(vm_yields >= 4);
        assert_eq!(50_000 - vm_st.remaining_fuel(), ref_out.telemetry.fuel_used);
    }

    #[test]
    fn etp_call_fiber_yield() {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // Types: 0: ()->(i32), 1: (i32)->(i32), 2: (i32,i32,i32,i32,i32)->(i32)
        let mut types = vec![3u8];
        types.extend_from_slice(&[0x60, 0, 1, 0x7F]);
        types.extend_from_slice(&[0x60, 1, 0x7F, 1, 0x7F]);
        types.extend_from_slice(&[0x60, 5, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F, 1, 0x7F]);
        wasm.extend_from_slice(&wasm_section(1, &types));

        let mut imp = vec![1u8];
        for s in ["velda", "etp_call"] {
            push_uleb128(&mut imp, s.len());
            imp.extend_from_slice(s.as_bytes());
        }
        imp.extend_from_slice(&[0x00, 0x02]);
        wasm.extend_from_slice(&wasm_section(2, &imp));
        wasm.extend_from_slice(&wasm_section(3, &[3, 0, 0, 1]));
        wasm.extend_from_slice(&wasm_section(5, &[1, 0, 1]));

        let mut exp = vec![4u8];
        for (name, kind, idx) in [
            ("memory", 0x02u8, 0u32),
            ("velda_arena_ptr", 0x00, 1),
            ("velda_arena_len", 0x00, 2),
            ("velda_handle", 0x00, 3),
        ] {
            push_uleb128(&mut exp, name.len());
            exp.extend_from_slice(name.as_bytes());
            exp.push(kind);
            push_uleb128(&mut exp, idx as usize);
        }
        wasm.extend_from_slice(&wasm_section(7, &exp));

        // handle(ctx=local 0):
        // 1) Read etp_buf_off = i32.load(ctx + 88), verify count = i32.load(etp_buf_off) == 1
        // 2) rv1 = etp_call(0, 16, 4, 24576, 64)
        // 3) rv2 = etp_call(0, 24576, rv1, 24704, 64)
        // 4) write OP_RESPOND(200, len=rv2, bytes=mem[24704..]) -> return ACTION_RESPOND (1)
        let mut handle_body: Vec<u8> = vec![
            0x01, 0x03, 0x7F, // local 1 = rv1, local 2 = rv2, local 3 = mut_ptr
            // Load etp_buf_off = mem[ctx + 88]; count = mem[etp_buf_off]; if count != 1 trap
            0x20, 0, 0x28, 0x02, 88, 0x28, 0x02, 0, 0x41, 1, 0x47, 0x04, 0x40, 0x00, 0x0B,
            // rv1 = etp_call(0, 16, 4, 24576, 64)
            0x41, 0, 0x41, 16, 0x41, 4, 0x41, 0x80, 0xC0, 0x01, 0x41, 0xC0, 0x00, 0x10, 0, 0x21, 1,
            // rv2 = etp_call(0, 24576, rv1, 24704, 64)
            0x41, 0, 0x41, 0x80, 0xC0, 0x01, 0x20, 1, 0x41, 0x80, 0xC1, 0x01, 0x41, 0xC0, 0x00,
            0x10, 0, 0x21, 2, // mut_ptr = i32.load(ctx + 52)
            0x20, 0, 0x28, 0x02, 52, 0x21, 3, // mem[mut_ptr] = OP_RESPOND (4)
            0x20, 3, 0x41, OP_RESPOND, 0x3A, 0x00, 0, // mem16[mut_ptr + 1] = 200
            0x20, 3, 0x41, 0xC8, 0x01, 0x3B, 0x00, 1, // mem32[mut_ptr + 3] = rv2
            0x20, 3, 0x20, 2, 0x36, 0x00, 3, // memory.copy(mut_ptr + 7, 24704, rv2)
            0x20, 3, 0x41, 7, 0x6A, 0x41, 0x80, 0xC1, 0x01, 0x20, 2, 0xFC, 0x0A, 0x00, 0x00,
            // ctx.mut_len (ctx + 60) = 7 + rv2
            0x20, 0, 0x20, 2, 0x41, 7, 0x6A, 0x36, 0x02, 60, // return ACTION_RESPOND (1)
            0x41, 1, 0x0B,
        ];
        // arena_ptr = 4096, arena_len = 16384
        let f_ptr = [0u8, 0x41, 0x80, 0x20, 0x0B];
        let f_len = [0u8, 0x41, 0x80, 0x80, 0x01, 0x0B];
        let mut code = vec![3u8];
        for f in [f_ptr.as_slice(), f_len.as_slice(), handle_body.as_slice()] {
            push_uleb128(&mut code, f.len());
            code.extend_from_slice(f);
        }
        let _ = &mut handle_body;
        wasm.extend_from_slice(&wasm_section(10, &code));

        // Active data at 16: b"ping"
        let mut data = vec![1u8, 0, 0x41, 16, 0x0B, 4];
        data.extend_from_slice(b"ping");
        wasm.extend_from_slice(&wasm_section(11, &data));

        let limits = ContainerLimits {
            max_etp_calls: 16,
            ..ContainerLimits::default()
        };
        let img = ContainerImage::from_wasm_serverless(&wasm, limits, 0).unwrap();
        let etp_table = BakedEtpTable::build(&[("redis-edge", 1)]).unwrap();
        let mut inst = img.instantiate_with_env_and_etp(&[], &etp_table).unwrap();

        let state = RequestState::new(99);
        let mut headers = HeaderWorkspace::default();
        let mut req_body = Body::Empty;
        let input = RequestInput {
            state: &state,
            phase: PHASE_PRE_UPSTREAM,
            method: HttpMethod::Get,
            status: 0,
            path: b"/etp",
            query: b"",
            client_ip: b"127.0.0.1",
            fail_mode: ContainerFailMode::FailClosed,
            fuel_limit: 50_000,
            need_start_ns: false,
            emit_log_store: false,
            capture_logs: false,
        };

        // 1. Native x86-64 fiber yield/resume
        let (mut run, mut step) =
            match inst.start_http_slice(&img, &input, 50_000, &mut headers, &mut req_body, None) {
                SliceStart::PendingEtp(r, call) => (r, SliceStep::PendingEtp(call)),
                _ => panic!("expected first ETP yield"),
            };
        let mut seen = Vec::new();
        let out = loop {
            match step {
                SliceStep::Done(o) => break o,
                SliceStep::Yielded { .. } => {
                    step = inst.resume_http_slice(
                        &img,
                        &input,
                        &mut run,
                        &mut headers,
                        &mut req_body,
                        None,
                    );
                }
                SliceStep::PendingEtp(call) => {
                    assert_eq!(call.binding_idx, 0);
                    let reply = if call.request == b"ping" {
                        b"pong1".as_slice()
                    } else {
                        b"pong2".as_slice()
                    };
                    seen.push(call.request);
                    step = inst.resume_http_slice_etp(
                        &img,
                        &input,
                        &mut run,
                        Ok(reply),
                        &mut headers,
                        &mut req_body,
                        None,
                    );
                }
            }
        };
        assert_eq!(seen, vec![b"ping".to_vec(), b"pong1".to_vec()]);
        assert_eq!(out.telemetry.etp_calls, 2);
        assert!(out.telemetry.trap.is_none());
        match out.action {
            Action::Respond(resp) => {
                assert_eq!(resp.status, StatusCode::OK);
                assert_eq!(resp.body.as_slice(), b"pong2");
            }
            other => panic!("expected Respond, got {other:?}"),
        }

        // 2. Portable VM parity
        let mut vm_host = ContainerHostCtx::with_etp(img.meta(), std::ptr::null_mut(), 0, 16, 1);
        let (mut vm_st, first) = start_vm_slice(
            &img.module,
            &mut inst.arena,
            &mut vm_host,
            img.module.export_handle,
            &[inst.arena_ptr as u64],
            50_000,
            50_000,
        )
        .unwrap();
        assert!(matches!(first, VmSliceResult::PendingEtp));
        let c1 = vm_host.pending_etp.take().unwrap();
        assert_eq!(c1.request, b"ping");
        inst.arena.linear_mem_mut()[c1.out_ptr as usize..c1.out_ptr as usize + 5]
            .copy_from_slice(b"pong1");
        vm_st.push_etp_return(&mut inst.arena, 5);
        let second =
            resume_vm_slice(&img.module, &mut inst.arena, &mut vm_host, &mut vm_st).unwrap();
        assert!(matches!(second, VmSliceResult::PendingEtp));
        let c2 = vm_host.pending_etp.take().unwrap();
        assert_eq!(c2.request, b"pong1");
        inst.arena.linear_mem_mut()[c2.out_ptr as usize..c2.out_ptr as usize + 5]
            .copy_from_slice(b"pong2");
        vm_st.push_etp_return(&mut inst.arena, 5);
        let third =
            resume_vm_slice(&img.module, &mut inst.arena, &mut vm_host, &mut vm_st).unwrap();
        assert!(matches!(third, VmSliceResult::Done(Some(1))));
    }
}
