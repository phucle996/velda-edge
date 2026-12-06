use parking_lot::Mutex;
use std::sync::Arc;

use crate::ffi::xdp_desc;
use crate::pool::XdpSlabLease;
use crate::rings::{CompletionRing, FillRing, TxRing};

pub struct XdpSender {
    tx: TxRing,
    comp: CompletionRing,
    fill: FillRing,
    desc_buffer: [xdp_desc; 32],
    addr_buffer: [u64; 32],
}

impl XdpSender {
    pub fn new(tx: TxRing, comp: CompletionRing, fill: FillRing) -> Self {
        Self {
            tx,
            comp,
            fill,
            desc_buffer: [xdp_desc::default(); 32],
            addr_buffer: [0u64; 32],
        }
    }

    pub fn send_batch(&mut self, slabs: &[XdpSlabLease]) -> usize {
        let count = slabs.len().min(self.desc_buffer.len());
        if count == 0 {
            return 0;
        }

        for (i, slab) in slabs.iter().take(count).enumerate() {
            self.desc_buffer[i] = xdp_desc {
                addr: slab.payload_umem_addr(),
                len: slab.payload_len() as u32,
                options: 0,
            };
        }

        self.tx.enqueue_batch(&self.desc_buffer[..count])
    }

    pub fn reclaim_and_refill(&mut self) -> usize {
        let count = self.comp.dequeue_batch(&mut self.addr_buffer);
        if count > 0 {
            self.fill.enqueue_batch(&self.addr_buffer[..count]);
        }
        count
    }

    #[inline]
    pub fn needs_wakeup(&self) -> bool {
        self.tx.needs_wakeup()
    }
}

pub struct XdpWriteHalf {
    inner: Arc<Mutex<XdpSender>>,
}

impl XdpWriteHalf {
    pub fn new(sender: XdpSender) -> Self {
        Self {
            inner: Arc::new(Mutex::new(sender)),
        }
    }

    pub fn send_batch(&self, slabs: &[XdpSlabLease]) -> usize {
        self.inner.lock().send_batch(slabs)
    }

    pub fn reclaim_and_refill(&self) -> usize {
        self.inner.lock().reclaim_and_refill()
    }
}
