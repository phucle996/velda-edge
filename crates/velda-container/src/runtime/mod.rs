pub mod arena;
pub mod exchange;
pub mod http;
pub mod pool;

use crate::abi::etp::{BakedEtpTable, PendingEtpCall};
use crate::abi::host::{ContainerHostCtx, ContainerTelemetry};
use crate::abi::meta::VeldaMeta;
use crate::engine::ExecBackend;
use crate::engine::vm::{VmSliceState, execute_vm};
#[cfg(target_arch = "x86_64")]
use crate::engine::x86_64::{NativeModule, NativeSliceState, compile_x86_64};
use crate::error::{ContainerError, ContainerTrap};
use crate::limits::ContainerLimits;
use crate::runtime::arena::ContainerArena;
use crate::runtime::exchange::{CTX_HEADER_LEN, META_SCRATCH_LEN, MIN_MUT_LOG_LEN};
use crate::wasm::validate::{ValidatedModule, decode_and_validate, decode_and_validate_serverless};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerFailMode {
    FailClosed,
    FailOpen,
}

pub struct ContainerImage {
    pub module: ValidatedModule,
    #[cfg(target_arch = "x86_64")]
    pub(crate) native: Option<NativeModule>,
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
            self.module.max_memory_pages,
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
        if let Some(init_fn) = self.module.export_initialize {
            let mut fuel = self
                .module
                .limits
                .max_fuel
                .max(crate::limits::MAX_FUEL_LIMIT);
            self.exec_raw(&mut arena, &mut host, init_fn, &[], &mut fuel)?;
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
        if end > arena.current_linear_len {
            return Err(ContainerError::Validation(format!(
                "guest arena [{arena_ptr}..{end}) exceeds module linear memory {}",
                arena.current_linear_len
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
        let body_cap = if self.module.serverless_auto_body {
            let avail = arena_len.saturating_sub(body_off + MIN_MUT_LOG_LEN);
            if avail >= 96 * 1024 {
                64 * 1024
            } else {
                (avail / 2) & !4095
            }
        } else if self.module.meta.body_mode.is_clone() {
            self.module.meta.body_max_bytes as usize
        } else {
            0
        };
        let mut_log_off = body_off + body_cap;
        let mut_log_cap = arena_len.saturating_sub(mut_log_off);
        if mut_log_cap < MIN_MUT_LOG_LEN {
            return Err(ContainerError::Validation(format!(
                "guest mutation log capacity {mut_log_cap} < {MIN_MUT_LOG_LEN}"
            )));
        }

        arena.snapshot_init_dirty_pages();

        Ok(ContainerInstance {
            arena,
            arena_ptr,
            arena_len,
            header_off,
            body_off,
            body_cap,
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
    pub(crate) header_off: usize,
    pub(crate) body_off: usize,
    pub body_cap: usize,
    pub(crate) mut_log_off: usize,
    pub(crate) mut_log_cap: usize,
    pub(crate) etp_binding_count: u16,
    pub(crate) prev_meta_len: usize,
    pub(crate) prev_header_len: usize,
    pub(crate) prev_body_len: usize,
    pub(crate) prev_mut_len: usize,
    pub(crate) prev_log_len: usize,
}

impl ContainerInstance {
    pub fn reset_dirty_memory(&mut self, image: &ContainerImage) -> Result<(), ContainerError> {
        self.arena.reset_after_trap();
        let mut host = ContainerHostCtx::new(image.module.meta, std::ptr::null_mut());
        if let Some(start_fn) = image.module.start_func {
            let mut fuel = image.module.limits.max_fuel;
            image.exec_raw(&mut self.arena, &mut host, start_fn, &[], &mut fuel)?;
        }
        if let Some(init_fn) = image.module.export_initialize {
            let mut fuel = image
                .module
                .limits
                .max_fuel
                .max(crate::limits::MAX_FUEL_LIMIT);
            image.exec_raw(&mut self.arena, &mut host, init_fn, &[], &mut fuel)?;
        }
        let mut fuel = 100_000;
        let _ = image.exec_raw(
            &mut self.arena,
            &mut host,
            image.module.export_arena_ptr,
            &[],
            &mut fuel,
        )?;
        self.prev_meta_len = 0;
        self.prev_header_len = 0;
        self.prev_body_len = 0;
        self.prev_mut_len = 0;
        self.prev_log_len = 0;
        self.arena.snapshot_init_dirty_pages();
        Ok(())
    }
}

#[derive(Debug)]
pub struct ContainerOutcome {
    pub action: velda_core::Action,
    pub telemetry: ContainerTelemetry,
    pub logs: Vec<String>,
}

pub enum SliceStart {
    Yielded(Box<ContainerSliceRun>),
    PendingEtp(Box<ContainerSliceRun>, PendingEtpCall),
    Done(ContainerOutcome),
}

#[derive(Debug)]
pub enum SliceStep {
    Yielded { yields: u32 },
    PendingEtp(PendingEtpCall),
    Done(ContainerOutcome),
}

pub(crate) enum SliceEngineState {
    #[cfg(target_arch = "x86_64")]
    Native(Box<NativeSliceState>),
    Vm(Box<VmSliceState>),
}

pub struct ContainerSliceRun {
    pub(crate) engine: SliceEngineState,
    pub(crate) t0: velda_core::clock::FastTimestamp,
    pub(crate) fuel_limit: u64,
    pub(crate) yields: u32,
    pub(crate) host_calls: u32,
    pub(crate) header_reads: u32,
    pub(crate) header_writes: u32,
    pub(crate) etp_calls: u32,
    pub(crate) pending_out: Option<(u32, u32)>,
}

// SAFETY: `ContainerSliceRun` is uniquely owned alongside its `ContainerInstance`, and `host_ctx`
// is cleared to null before returning `Yielded` or `PendingEtp`, so no transient borrow escapes.
unsafe impl Send for ContainerSliceRun {}

pub struct RequestInput<'a> {
    pub state: &'a velda_core::RequestState,
    pub phase: u32,
    pub method: velda_core::HttpMethod,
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
