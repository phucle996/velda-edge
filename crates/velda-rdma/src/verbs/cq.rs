use std::os::fd::RawFd;
use std::os::raw::c_int;
use std::sync::Arc;

use crate::error::RdmaError;
use crate::ffi::{IbvLib, get_ibv_lib, ibv_comp_channel, ibv_cq, ibv_wc};
use crate::verbs::device::RdmaContext;

pub struct CompletionQueue {
    raw: *mut ibv_cq,
    channel: *mut ibv_comp_channel,
    _context: Arc<RdmaContext>,
    lib: &'static IbvLib,
}

// SAFETY: libibverbs CQ and completion channel handles are thread-safe to transfer across threads.
unsafe impl Send for CompletionQueue {}
// SAFETY: libibverbs CQ operations are thread-safe and lifetime is pinned by `_context`.
unsafe impl Sync for CompletionQueue {}

impl CompletionQueue {
    pub fn new(
        context: Arc<RdmaContext>,
        cqe: u32,
        with_channel: bool,
    ) -> Result<Arc<Self>, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;

        let mut channel_ptr = std::ptr::null_mut();
        if with_channel {
            // SAFETY: `context.raw()` is a valid open `ibv_context`.
            channel_ptr = unsafe { (lib.create_comp_channel)(context.raw()) };
            if channel_ptr.is_null() {
                return Err(RdmaError::Verbs(
                    "Failed to create completion channel (ibv_create_comp_channel)".into(),
                    std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
                ));
            }

            // SAFETY: `channel_ptr` is non-null and points to a valid `ibv_comp_channel`.
            let fd = unsafe { (*channel_ptr).fd };
            // SAFETY: `fd` is a valid completion-channel file descriptor; `channel_ptr` is destroyed on failure.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                if flags < 0 {
                    (lib.destroy_comp_channel)(channel_ptr);
                    return Err(RdmaError::Verbs(
                        "Failed to get completion channel FD flags (fcntl F_GETFL)".into(),
                        std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
                    ));
                }
                if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                    (lib.destroy_comp_channel)(channel_ptr);
                    return Err(RdmaError::Verbs(
                        "Failed to set completion channel FD to O_NONBLOCK (fcntl F_SETFL)".into(),
                        std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
                    ));
                }
            }
        }

        // SAFETY: `context.raw()` is valid and `channel_ptr` is either null or a valid channel on `context`.
        let cq_ptr = unsafe {
            (lib.create_cq)(
                context.raw(),
                cqe as c_int,
                std::ptr::null_mut(),
                channel_ptr,
                0,
            )
        };

        if cq_ptr.is_null() {
            if !channel_ptr.is_null() {
                // SAFETY: `channel_ptr` was created above and has no associated CQ.
                unsafe { (lib.destroy_comp_channel)(channel_ptr) };
            }
            return Err(RdmaError::Verbs(
                "Failed to create completion queue (ibv_create_cq)".into(),
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
            ));
        }

        Ok(Arc::new(Self {
            raw: cq_ptr,
            channel: channel_ptr,
            _context: context,
            lib,
        }))
    }

    #[inline(always)]
    pub(crate) fn raw(&self) -> *mut ibv_cq {
        self.raw
    }

    #[inline(always)]
    pub(crate) fn channel_fd(&self) -> Option<RawFd> {
        if self.channel.is_null() {
            None
        } else {
            // SAFETY: `self.channel` is non-null and valid for the lifetime of `self`.
            Some(unsafe { (*self.channel).fd })
        }
    }

    #[inline(always)]
    pub fn poll(&self, wc: &mut [ibv_wc]) -> Result<usize, RdmaError> {
        // SAFETY: `self.raw` is a valid CQ and `wc` holds `wc.len()` writable entries.
        let ret = unsafe { crate::ffi::ibv_poll_cq(self.raw, wc.len() as c_int, wc.as_mut_ptr()) };

        if ret < 0 {
            Err(RdmaError::Verbs(
                "Failed to poll CQ (ibv_poll_cq)".into(),
                ret,
            ))
        } else {
            Ok(ret as usize)
        }
    }

    #[inline(always)]
    pub fn req_notify(&self, solicited_only: bool) -> Result<(), RdmaError> {
        // SAFETY: `self.raw` is a valid CQ handle.
        let ret = unsafe { crate::ffi::ibv_req_notify_cq(self.raw, solicited_only as c_int) };
        if ret != 0 {
            Err(RdmaError::Verbs(
                "Failed to arm CQ notification (ibv_req_notify_cq)".into(),
                ret,
            ))
        } else {
            Ok(())
        }
    }

    pub fn get_and_ack_event(&self) -> Result<(), RdmaError> {
        if self.channel.is_null() {
            return Ok(());
        }

        let mut cq_ptr = std::ptr::null_mut();
        let mut cq_context = std::ptr::null_mut();

        // SAFETY: `self.channel` is non-null and valid; output pointers are valid stack locations.
        let ret = unsafe { (self.lib.get_cq_event)(self.channel, &mut cq_ptr, &mut cq_context) };
        if ret != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EAGAIN)
                || err.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Ok(());
            }
            return Err(RdmaError::Verbs(
                "Failed to get CQ event (ibv_get_cq_event)".into(),
                ret,
            ));
        }

        // SAFETY: `self.raw` is valid and exactly one event was retrieved above.
        unsafe { (self.lib.ack_cq_events)(self.raw, 1) };
        Ok(())
    }
}

impl Drop for CompletionQueue {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is owned by `self` and destroyed before its channel and context.
            unsafe { (self.lib.destroy_cq)(self.raw) };
        }
        if !self.channel.is_null() {
            // SAFETY: `self.channel` is owned by `self` and the associated CQ is already destroyed.
            unsafe { (self.lib.destroy_comp_channel)(self.channel) };
        }
    }
}
