use http::header::{HeaderName, HeaderValue};
use velda_core::HeaderWorkspace;

use crate::abi::etp::{
    ETP_ERR_BUDGET_EXCEEDED, ETP_ERR_DISABLED, ETP_ERR_INVALID_BINDING, ETP_ERR_INVALID_MEMORY,
    ETP_ERR_MALFORMED_REQUEST, MAX_ETP_REQUEST_BYTES, PendingEtpCall,
};
use crate::abi::meta::{HeaderMode, VeldaMeta};
use crate::error::ContainerTrap;
use crate::limits::MAX_ETP_CALLS;
use crate::runtime::arena::ContainerArena;
use crate::wasm::decode::HostFuncId;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ContainerTelemetry {
    pub start_ns: u64,
    pub duration_ns: u64,
    pub fuel_used: u64,
    pub fuel_limit: u64,
    pub host_calls: u32,
    pub header_reads: u32,
    pub header_writes: u32,
    pub etp_calls: u32,
    pub dirty_pages: u32,
    pub linear_memory_bytes: usize,
    pub rodata_bytes: u32,
    pub log_bytes: u32,
    pub log_truncated: bool,
    pub trap: Option<ContainerTrap>,
}

pub enum HostDispatch {
    Return(Option<i32>),
    PendingEtp(PendingEtpCall),
}

#[repr(C)]
pub struct ContainerHostCtx {
    pub meta: VeldaMeta,
    pub headers_ptr: *mut HeaderWorkspace,
    pub host_calls: u32,
    pub header_reads: u32,
    pub header_writes: u32,
    pub etp_calls: u32,
    pub etp_binding_count: u16,
    pub allow_etp_yield: bool,
    pub pending_etp: Option<PendingEtpCall>,
}

impl ContainerHostCtx {
    #[inline]
    pub fn new(meta: VeldaMeta, headers: *mut HeaderWorkspace) -> Self {
        Self {
            meta,
            headers_ptr: headers,
            host_calls: 0,
            header_reads: 0,
            header_writes: 0,
            etp_calls: 0,
            etp_binding_count: 0,
            allow_etp_yield: false,
            pending_etp: None,
        }
    }

    #[inline]
    pub fn with_etp(
        meta: VeldaMeta,
        headers: *mut HeaderWorkspace,
        etp_calls_used: u32,
        etp_binding_count: u16,
    ) -> Self {
        Self {
            meta,
            headers_ptr: headers,
            host_calls: 0,
            header_reads: 0,
            header_writes: 0,
            etp_calls: etp_calls_used,
            etp_binding_count,
            allow_etp_yield: true,
            pending_etp: None,
        }
    }

    #[inline]
    pub fn dispatch(
        &mut self,
        id: HostFuncId,
        arena: &mut ContainerArena,
        args: [u32; 5],
    ) -> Result<HostDispatch, ContainerTrap> {
        self.host_calls = self.host_calls.saturating_add(1);
        match id {
            HostFuncId::HeaderGet => {
                self.header_reads = self.header_reads.saturating_add(1);
                if self.meta.header_mode == HeaderMode::None || self.headers_ptr.is_null() {
                    return Ok(HostDispatch::Return(Some(-2)));
                }
                let [name_ptr, name_len, out_ptr, out_cap, _] = args;
                let Some(name_slice) = arena.read_host_slice(name_ptr, name_len) else {
                    return Ok(HostDispatch::Return(Some(-3)));
                };
                let mut name_buf = [0u8; 128];
                if name_slice.len() > name_buf.len() {
                    return Ok(HostDispatch::Return(Some(-1)));
                }
                for (i, &b) in name_slice.iter().enumerate() {
                    name_buf[i] = b.to_ascii_lowercase();
                }
                let Ok(lower_str) = std::str::from_utf8(&name_buf[..name_slice.len()]) else {
                    return Ok(HostDispatch::Return(Some(-1)));
                };
                // SAFETY: `headers_ptr` borrows the active `HeaderWorkspace` for this synchronous call.
                let Some(val) = (unsafe { &*self.headers_ptr })
                    .get(lower_str)
                    .map(|v| v.as_bytes())
                else {
                    return Ok(HostDispatch::Return(Some(-1)));
                };
                let copy_len = val.len().min(out_cap as usize);
                let Some(dst) = arena.write_host_slice_mut(out_ptr, copy_len)? else {
                    return Ok(HostDispatch::Return(Some(-3)));
                };
                dst.copy_from_slice(&val[..copy_len]);
                Ok(HostDispatch::Return(Some(copy_len as i32)))
            }
            HostFuncId::HeaderSet => {
                self.header_writes = self.header_writes.saturating_add(1);
                if self.meta.header_mode != HeaderMode::RefMut || self.headers_ptr.is_null() {
                    return Ok(HostDispatch::Return(Some(-2)));
                }
                let [name_ptr, name_len, val_ptr, val_len, _] = args;
                let Some(name_slice) = arena.read_host_slice(name_ptr, name_len) else {
                    return Ok(HostDispatch::Return(Some(-3)));
                };
                let Ok(name) = HeaderName::from_bytes(name_slice) else {
                    return Ok(HostDispatch::Return(Some(-4)));
                };
                let Some(val_slice) = arena.read_host_slice(val_ptr, val_len) else {
                    return Ok(HostDispatch::Return(Some(-3)));
                };
                let Ok(val) = HeaderValue::from_bytes(val_slice) else {
                    return Ok(HostDispatch::Return(Some(-4)));
                };
                // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
                let ws = unsafe { &mut *self.headers_ptr };
                if ws.is_bypass(&name) {
                    return Ok(HostDispatch::Return(Some(-5)));
                }
                ws.insert(name, val);
                Ok(HostDispatch::Return(Some(0)))
            }
            HostFuncId::HeaderDel => {
                self.header_writes = self.header_writes.saturating_add(1);
                if self.meta.header_mode != HeaderMode::RefMut || self.headers_ptr.is_null() {
                    return Ok(HostDispatch::Return(Some(-2)));
                }
                let [name_ptr, name_len, _, _, _] = args;
                let Some(name_slice) = arena.read_host_slice(name_ptr, name_len) else {
                    return Ok(HostDispatch::Return(Some(-3)));
                };
                let Ok(name) = HeaderName::from_bytes(name_slice) else {
                    return Ok(HostDispatch::Return(Some(-4)));
                };
                // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
                let ws = unsafe { &mut *self.headers_ptr };
                if ws.is_bypass(&name) {
                    return Ok(HostDispatch::Return(Some(-5)));
                }
                ws.remove(&name);
                Ok(HostDispatch::Return(Some(0)))
            }
            HostFuncId::EtpCall => {
                if !self.allow_etp_yield || self.etp_binding_count == 0 {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_DISABLED)));
                }
                let [binding_idx_raw, req_ptr, req_len, out_ptr, out_cap] = args;
                if binding_idx_raw >= self.etp_binding_count as u32 {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_INVALID_BINDING)));
                }
                if self.etp_calls >= MAX_ETP_CALLS {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_BUDGET_EXCEEDED)));
                }
                if req_len as usize > MAX_ETP_REQUEST_BYTES {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_MALFORMED_REQUEST)));
                }
                let Some(req_slice) = arena.read_host_slice(req_ptr, req_len) else {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_INVALID_MEMORY)));
                };
                let request = req_slice.to_vec();
                if arena
                    .layout
                    .check_host_write(arena.current_linear_len, out_ptr, out_cap as usize)?
                    .is_none()
                {
                    return Ok(HostDispatch::Return(Some(ETP_ERR_INVALID_MEMORY)));
                }
                self.etp_calls = self.etp_calls.saturating_add(1);
                Ok(HostDispatch::PendingEtp(PendingEtpCall {
                    binding_idx: binding_idx_raw as u16,
                    request,
                    out_ptr,
                    out_cap,
                }))
            }
        }
    }
}
