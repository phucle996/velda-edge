use std::os::raw::c_void;
use std::sync::Arc;

use crate::error::RdmaError;
use crate::ffi::{IBV_ACCESS_LOCAL_WRITE, IbvLib, get_ibv_lib, ibv_mr};
use crate::verbs::pd::ProtectionDomain;

pub struct MemoryRegion {
    raw: *mut ibv_mr,
    addr: u64,
    length: usize,
    lkey: u32,
    rkey: u32,
    _pd: Arc<ProtectionDomain>,
    lib: &'static IbvLib,
}

// SAFETY: libibverbs `ibv_mr` handles are safe to send across threads; `_pd` keeps PD alive.
unsafe impl Send for MemoryRegion {}
// SAFETY: `MemoryRegion` exposes only immutable metadata (`lkey`, `rkey`, `addr`, `length`, `pd`).
unsafe impl Sync for MemoryRegion {}

impl MemoryRegion {
    pub fn register(
        pd: Arc<ProtectionDomain>,
        ptr: *mut u8,
        len: usize,
        access_flags: u32,
    ) -> Result<Self, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;
        // SAFETY: `pd.raw()` is valid; caller guarantees `ptr..ptr+len` remains valid until `MemoryRegion` drops.
        let mr_ptr =
            unsafe { (lib.reg_mr)(pd.raw(), ptr as *mut c_void, len, access_flags as i32) };

        if mr_ptr.is_null() {
            return Err(RdmaError::Verbs(
                format!("Failed to register Memory Region of {len} bytes (ibv_reg_mr)"),
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
            ));
        }

        // SAFETY: `mr_ptr` is non-null and initialized by `ibv_reg_mr`.
        let (lkey, rkey) = unsafe { ((*mr_ptr).lkey, (*mr_ptr).rkey) };

        Ok(Self {
            raw: mr_ptr,
            addr: ptr as u64,
            length: len,
            lkey,
            rkey,
            _pd: pd,
            lib,
        })
    }

    pub fn register_slice(pd: Arc<ProtectionDomain>, slice: &mut [u8]) -> Result<Self, RdmaError> {
        Self::register(pd, slice.as_mut_ptr(), slice.len(), IBV_ACCESS_LOCAL_WRITE)
    }

    pub fn register_slice_with_access(
        pd: Arc<ProtectionDomain>,
        slice: &mut [u8],
        access_flags: u32,
    ) -> Result<Self, RdmaError> {
        Self::register(pd, slice.as_mut_ptr(), slice.len(), access_flags)
    }

    #[inline(always)]
    pub fn lkey(&self) -> u32 {
        self.lkey
    }

    #[inline(always)]
    pub fn rkey(&self) -> u32 {
        self.rkey
    }

    #[inline(always)]
    pub fn addr(&self) -> u64 {
        self.addr
    }

    #[inline(always)]
    pub fn length(&self) -> usize {
        self.length
    }

    #[inline(always)]
    pub fn pd(&self) -> &Arc<ProtectionDomain> {
        &self._pd
    }
}

impl Drop for MemoryRegion {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is owned by `self` and deregistered before `_pd` drops.
            unsafe { (self.lib.dereg_mr)(self.raw) };
        }
    }
}
