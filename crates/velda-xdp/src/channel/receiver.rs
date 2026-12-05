use parking_lot::Mutex;
use std::sync::Arc;

use crate::error::Result;
use crate::ffi::xdp_desc;
use crate::pool::{XdpSlabArena, XdpSlabLease};
use crate::rings::RxRing;

pub struct XdpReceiver {
    rx: RxRing,
    arena: XdpSlabArena,
    desc_buffer: [xdp_desc; 32],
}

impl XdpReceiver {
    pub fn new(rx: RxRing, arena: XdpSlabArena) -> Self {
        Self {
            rx,
            arena,
            desc_buffer: [xdp_desc::default(); 32],
        }
    }

    pub fn recv_batch(&mut self, out: &mut Vec<XdpSlabLease>) -> Result<usize> {
        let count = self.rx.dequeue_batch(&mut self.desc_buffer);
        if count == 0 {
            return Ok(0);
        }

        let frame_size = self.arena.frame_size() as u64;
        for desc in &self.desc_buffer[..count] {
            let frame_idx = (desc.addr / frame_size) as u32;
            let lease = self.arena.lease_by_index(frame_idx, desc.len as usize)?;
            out.push(lease);
        }

        Ok(count)
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        self.rx.needs_wakeup()
    }
}

pub struct XdpReadHalf {
    inner: Arc<Mutex<XdpReceiver>>,
}

impl XdpReadHalf {
    pub fn new(receiver: XdpReceiver) -> Self {
        Self {
            inner: Arc::new(Mutex::new(receiver)),
        }
    }

    pub fn recv_batch(&self, out: &mut Vec<XdpSlabLease>) -> Result<usize> {
        self.inner.lock().recv_batch(out)
    }
}
