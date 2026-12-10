use std::collections::BTreeMap;
use std::sync::Arc;

use http::header::{HeaderName, HeaderValue};
use velda_core::HeaderWorkspace;

use crate::error::ContainerTrap;
use crate::meta::{HeaderMode, VeldaMeta};
use crate::wasm::HostFuncId;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ContainerTelemetry {
    pub start_ns: u64,
    pub duration_ns: u64,
    pub fuel_used: u64,
    pub fuel_limit: u64,
    pub host_calls: u32,
    pub header_reads: u32,
    pub header_writes: u32,
    pub dirty_pages: u32,
    pub linear_memory_bytes: usize,
    pub rodata_bytes: u32,
    pub log_bytes: u32,
    pub log_truncated: bool,
    pub trap: Option<ContainerTrap>,
}

#[repr(C)]
pub struct ContainerHostCtx {
    pub meta: VeldaMeta,
    pub headers_ptr: *mut HeaderWorkspace,
    pub params_ptr: *const BTreeMap<String, String>,
    pub host_calls: u32,
    pub header_reads: u32,
    pub header_writes: u32,
}

impl ContainerHostCtx {
    #[inline]
    pub fn new(
        meta: VeldaMeta,
        headers: *mut HeaderWorkspace,
        params: &Arc<BTreeMap<String, String>>,
    ) -> Self {
        Self {
            meta,
            headers_ptr: headers,
            params_ptr: Arc::as_ptr(params),
            host_calls: 0,
            header_reads: 0,
            header_writes: 0,
        }
    }

    #[inline]
    pub fn dispatch(
        &mut self,
        id: HostFuncId,
        mem: &mut [u8],
        rodata_end: u32,
        writable_len: usize,
        args: [u32; 4],
    ) -> Result<Option<i32>, ContainerTrap> {
        self.host_calls = self.host_calls.saturating_add(1);
        match id {
            HostFuncId::HeaderGet => {
                self.header_reads = self.header_reads.saturating_add(1);
                Ok(Some(self.header_get(
                    mem,
                    rodata_end,
                    writable_len,
                    args[0],
                    args[1],
                    args[2],
                    args[3],
                )?))
            }
            HostFuncId::HeaderSet => {
                self.header_writes = self.header_writes.saturating_add(1);
                Ok(Some(
                    self.header_set(mem, args[0], args[1], args[2], args[3]),
                ))
            }
            HostFuncId::HeaderDel => {
                self.header_writes = self.header_writes.saturating_add(1);
                Ok(Some(self.header_del(mem, args[0], args[1])))
            }
            HostFuncId::ParamGet => Ok(Some(self.param_get(
                mem,
                rodata_end,
                writable_len,
                args[0],
                args[1],
                args[2],
                args[3],
            )?)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn header_get(
        &self,
        mem: &mut [u8],
        rodata_end: u32,
        writable_len: usize,
        name_ptr: u32,
        name_len: u32,
        out_ptr: u32,
        out_cap: u32,
    ) -> Result<i32, ContainerTrap> {
        if self.meta.header_mode == HeaderMode::None || self.headers_ptr.is_null() {
            return Ok(-2);
        }
        let n_start = name_ptr as usize;
        let Some(n_end) = n_start.checked_add(name_len as usize) else {
            return Ok(-3);
        };
        let Some(name_slice) = mem.get(n_start..n_end) else {
            return Ok(-3);
        };
        let Ok(name_str) = std::str::from_utf8(name_slice) else {
            return Ok(-1);
        };
        let mut name_buf = [0u8; 128];
        if name_str.len() > name_buf.len() {
            return Ok(-1);
        }
        for (i, b) in name_str.bytes().enumerate() {
            name_buf[i] = b.to_ascii_lowercase();
        }
        let Ok(lower_str) = std::str::from_utf8(&name_buf[..name_str.len()]) else {
            return Ok(-1);
        };
        // SAFETY: `headers_ptr` borrows the active `HeaderWorkspace` for this synchronous call.
        let val_bytes = unsafe { &*self.headers_ptr }
            .get(lower_str)
            .map(|v| v.as_bytes());
        let Some(val) = val_bytes else {
            return Ok(-1);
        };
        let copy_len = val.len().min(out_cap as usize);
        if copy_len > 0 && out_ptr < rodata_end {
            return Err(ContainerTrap::ReadOnlyMemoryWrite {
                addr: out_ptr,
                rodata_end,
                func_idx: u32::MAX,
            });
        }
        let o_start = out_ptr as usize;
        let Some(o_end) = o_start.checked_add(copy_len) else {
            return Ok(-3);
        };
        if o_end > writable_len {
            return Ok(-3);
        }
        let Some(dst) = mem.get_mut(o_start..o_end) else {
            return Ok(-3);
        };
        dst.copy_from_slice(&val[..copy_len]);
        Ok(copy_len as i32)
    }

    fn header_set(
        &self,
        mem: &[u8],
        name_ptr: u32,
        name_len: u32,
        val_ptr: u32,
        val_len: u32,
    ) -> i32 {
        if self.meta.header_mode != HeaderMode::RefMut || self.headers_ptr.is_null() {
            return -2;
        }
        let Some(name_slice) =
            mem.get(name_ptr as usize..(name_ptr as usize).saturating_add(name_len as usize))
        else {
            return -3;
        };
        let Some(val_slice) =
            mem.get(val_ptr as usize..(val_ptr as usize).saturating_add(val_len as usize))
        else {
            return -3;
        };
        let Ok(name) = HeaderName::from_bytes(name_slice) else {
            return -4;
        };
        let Ok(val) = HeaderValue::from_bytes(val_slice) else {
            return -4;
        };
        // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
        unsafe { &mut *self.headers_ptr }.insert(name, val);
        0
    }

    fn header_del(&self, mem: &[u8], name_ptr: u32, name_len: u32) -> i32 {
        if self.meta.header_mode != HeaderMode::RefMut || self.headers_ptr.is_null() {
            return -2;
        }
        let Some(name_slice) =
            mem.get(name_ptr as usize..(name_ptr as usize).saturating_add(name_len as usize))
        else {
            return -3;
        };
        let Ok(name) = HeaderName::from_bytes(name_slice) else {
            return -4;
        };
        // SAFETY: `headers_ptr` uniquely borrows the active `HeaderWorkspace` during this synchronous call.
        unsafe { &mut *self.headers_ptr }.remove(&name);
        0
    }

    #[allow(clippy::too_many_arguments)]
    fn param_get(
        &self,
        mem: &mut [u8],
        rodata_end: u32,
        writable_len: usize,
        key_ptr: u32,
        key_len: u32,
        out_ptr: u32,
        out_cap: u32,
    ) -> Result<i32, ContainerTrap> {
        if self.params_ptr.is_null() {
            return Ok(-1);
        }
        let Some(k_slice) =
            mem.get(key_ptr as usize..(key_ptr as usize).saturating_add(key_len as usize))
        else {
            return Ok(-3);
        };
        let Ok(k_str) = std::str::from_utf8(k_slice) else {
            return Ok(-1);
        };
        // SAFETY: `params_ptr` points to the live `Arc<BTreeMap<String, String>>` held by the caller.
        let Some(val) = unsafe { &*self.params_ptr }.get(k_str) else {
            return Ok(-1);
        };
        let bytes = val.as_bytes();
        let copy_len = bytes.len().min(out_cap as usize);
        if copy_len > 0 && out_ptr < rodata_end {
            return Err(ContainerTrap::ReadOnlyMemoryWrite {
                addr: out_ptr,
                rodata_end,
                func_idx: u32::MAX,
            });
        }
        let o_start = out_ptr as usize;
        let Some(o_end) = o_start.checked_add(copy_len) else {
            return Ok(-3);
        };
        if o_end > writable_len {
            return Ok(-3);
        }
        let Some(dst) = mem.get_mut(o_start..o_end) else {
            return Ok(-3);
        };
        dst.copy_from_slice(&bytes[..copy_len]);
        Ok(copy_len as i32)
    }
}
