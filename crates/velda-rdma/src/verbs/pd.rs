use std::sync::Arc;

use crate::error::RdmaError;
use crate::ffi::{IbvLib, get_ibv_lib, ibv_pd};
use crate::verbs::device::RdmaContext;

pub struct ProtectionDomain {
    raw: *mut ibv_pd,
    _context: Arc<RdmaContext>,
    lib: &'static IbvLib,
}

// SAFETY: libibverbs `ibv_pd` handles are thread-safe to send across threads; `_context` keeps context alive.
unsafe impl Send for ProtectionDomain {}
// SAFETY: libibverbs PD verbs (`reg_mr`, `create_qp`) are thread-safe across shared references.
unsafe impl Sync for ProtectionDomain {}

impl ProtectionDomain {
    pub fn new(context: Arc<RdmaContext>) -> Result<Arc<Self>, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;
        // SAFETY: `context.raw()` is a valid open `ibv_context`.
        let pd_ptr = unsafe { (lib.alloc_pd)(context.raw()) };
        if pd_ptr.is_null() {
            return Err(RdmaError::Verbs(
                "Failed to allocate Protection Domain (ibv_alloc_pd)".into(),
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
            ));
        }

        Ok(Arc::new(Self {
            raw: pd_ptr,
            _context: context,
            lib,
        }))
    }

    pub(crate) fn raw(&self) -> *mut ibv_pd {
        self.raw
    }

    #[inline(always)]
    pub fn context(&self) -> &Arc<RdmaContext> {
        &self._context
    }
}

impl Drop for ProtectionDomain {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is owned by `self` and deallocated before `_context` drops.
            unsafe { (self.lib.dealloc_pd)(self.raw) };
        }
    }
}
