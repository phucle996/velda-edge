use std::sync::Arc;

use crate::error::RdmaError;
use crate::ffi::{
    IbvLib, c_str_to_string, get_ibv_lib, ibv_context, ibv_device, ibv_gid, ibv_port_attr,
};

pub struct RdmaDevice {
    raw: *mut ibv_device,
    name: String,
}

// SAFETY: `ibv_device` descriptors returned by libibverbs are immutable handles safe to send.
unsafe impl Send for RdmaDevice {}
// SAFETY: `RdmaDevice` only reads immutable metadata and calls thread-safe `ibv_open_device`.
unsafe impl Sync for RdmaDevice {}

impl RdmaDevice {
    pub fn list_all() -> Result<Vec<Self>, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;
        let mut num_devices = 0;
        // SAFETY: `num_devices` is a valid out-parameter for `ibv_get_device_list`.
        let list = unsafe { (lib.get_device_list)(&mut num_devices) };

        if list.is_null() || num_devices == 0 {
            if !list.is_null() {
                // SAFETY: `list` was returned by `ibv_get_device_list`.
                unsafe { (lib.free_device_list)(list) };
            }
            return Ok(Vec::new());
        }

        let mut devices = Vec::with_capacity(num_devices as usize);
        for i in 0..num_devices as usize {
            // SAFETY: `i < num_devices` within the device array returned by `ibv_get_device_list`.
            let dev_ptr = unsafe { *list.add(i) };
            if !dev_ptr.is_null() {
                // SAFETY: `dev_ptr` is non-null and `ibv_get_device_name` returns a NUL-terminated C string.
                let name = unsafe { c_str_to_string((lib.get_device_name)(dev_ptr)) };
                devices.push(Self { raw: dev_ptr, name });
            }
        }

        // SAFETY: `list` was allocated by `ibv_get_device_list` and is freed once.
        unsafe { (lib.free_device_list)(list) };
        Ok(devices)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn open(&self) -> Result<Arc<RdmaContext>, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;
        // SAFETY: `self.raw` is a valid `ibv_device` pointer obtained from `ibv_get_device_list`.
        let ctx_ptr = unsafe { (lib.open_device)(self.raw) };
        if ctx_ptr.is_null() {
            return Err(RdmaError::Verbs(
                format!("Failed to open device '{}'", self.name),
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
            ));
        }

        Ok(Arc::new(RdmaContext {
            raw: ctx_ptr,
            device_name: self.name.clone(),
            lib,
        }))
    }
}

pub struct RdmaContext {
    raw: *mut ibv_context,
    device_name: String,
    lib: &'static IbvLib,
}

// SAFETY: libibverbs device contexts are thread-safe to transfer across threads.
unsafe impl Send for RdmaContext {}
// SAFETY: All `ibv_context` query/allocation verbs are thread-safe in libibverbs.
unsafe impl Sync for RdmaContext {}

impl RdmaContext {
    pub(crate) fn raw(&self) -> *mut ibv_context {
        self.raw
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn query_port(&self, port: u8) -> Result<ibv_port_attr, RdmaError> {
        let mut attr = ibv_port_attr::default();
        // SAFETY: `self.raw` is a valid open context and `attr` is a writable stack struct.
        let ret = unsafe { (self.lib.query_port)(self.raw, port, &mut attr) };
        if ret != 0 {
            return Err(RdmaError::Verbs(
                format!("Failed to query port {port} on '{}'", self.device_name),
                ret,
            ));
        }
        Ok(attr)
    }

    pub fn query_gid(&self, port: u8, index: i32) -> Result<ibv_gid, RdmaError> {
        let mut gid = ibv_gid::default();
        // SAFETY: `self.raw` is a valid open context and `gid` is a writable stack struct.
        let ret = unsafe { (self.lib.query_gid)(self.raw, port, index, &mut gid) };
        if ret != 0 {
            return Err(RdmaError::Verbs(
                format!("Failed to query GID {index} on port {port}"),
                ret,
            ));
        }
        Ok(gid)
    }
}

impl Drop for RdmaContext {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is exclusively owned by this `RdmaContext` and closed once on drop.
            unsafe { (self.lib.close_device)(self.raw) };
        }
    }
}
