use bytes::Bytes;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;

use crate::channel::flow_control::CreditFlowControl;
use crate::channel::poller::AdaptiveCqPoller;
use crate::channel::wr::{SendWrBuilder, build_recv_wr};
use crate::config::RdmaConfig;
use crate::error::RdmaError;
use crate::ffi::ibv_sge;
use crate::verbs::cq::CompletionQueue;
use crate::verbs::mr::MemoryRegion;
use crate::verbs::pd::ProtectionDomain;
use crate::verbs::qp::QueuePair;

pub const DEFAULT_CHANNEL_SLOT_SIZE: usize = 65536;
const WR_ID_SEND: u64 = 100;
pub const RDMA_FLAG_EOF: u32 = 0x8000_0000;
pub const RDMA_CREDIT_MASK: u32 = 0x7FFF_FFFF;

pub(crate) struct HardwareChannelShared {
    qp: Arc<QueuePair>,
    send_cq: Arc<CompletionQueue>,
    _recv_cq: Arc<CompletionQueue>,
    mr: Option<MemoryRegion>,
    raw_buf: *mut u8,
    buf_len: usize,
    lkey: u32,
    healthy: AtomicBool,
}

// SAFETY: `raw_buf` is exclusively owned by `HardwareChannelShared`; send and recv slot
// ranges are disjoint and each side is serialized by its respective AsyncMutex.
unsafe impl Send for HardwareChannelShared {}
// SAFETY: Shared fields use atomics or disjoint slot regions serialized by per-direction locks.
unsafe impl Sync for HardwareChannelShared {}

struct InFlightGuard<'a> {
    qp: &'a QueuePair,
    healthy: &'a AtomicBool,
    completed: bool,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            let _ = self.qp.to_reset();
            self.healthy.store(false, Ordering::Release);
        }
    }
}

impl Drop for HardwareChannelShared {
    fn drop(&mut self) {
        let _ = self.qp.to_reset();
        self.mr.take();

        if !self.raw_buf.is_null() {
            // SAFETY: QP is reset and MR is deregistered; `raw_buf`/`buf_len` came from `Box::into_raw`.
            unsafe {
                let _ = Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    self.raw_buf,
                    self.buf_len,
                ));
            }
        }
    }
}

pub struct HardwareSender {
    shared: Arc<HardwareChannelShared>,
    send_poller: AdaptiveCqPoller,
    flow_control: Arc<CreditFlowControl>,
    send_lock: AsyncMutex<u64>,
    max_send_wr: u32,
    timeout: Duration,
}

// SAFETY: `HardwareSender` serializes all send-slot mutations and QP posts via `send_lock`.
unsafe impl Send for HardwareSender {}
// SAFETY: All interior state is either immutable, atomic, or guarded by `send_lock`.
unsafe impl Sync for HardwareSender {}

impl HardwareSender {
    #[inline]
    fn next_send_slot(&self, seq: &mut u64) -> (usize, usize) {
        let slot_idx = (*seq as usize) % (self.max_send_wr as usize);
        *seq = seq.wrapping_add(1);
        (slot_idx, slot_idx * DEFAULT_CHANNEL_SLOT_SIZE)
    }

    async fn drain_leftover_credits(&self, seq: &mut u64) {
        let leftover = self.flow_control.take_pending_replenishment();
        if leftover == 0 {
            return;
        }
        let (slot_idx, offset) = self.next_send_slot(seq);
        let posted = {
            // SAFETY: `slot_idx < max_send_wr` and `offset < buf_len`.
            let ptr = unsafe { self.shared.raw_buf.add(offset) };
            let sge = [ibv_sge {
                addr: ptr as u64,
                length: 0,
                lkey: self.shared.lkey,
            }];
            let mut builder = SendWrBuilder::send(slot_idx as u64, &sge, leftover, true);
            // SAFETY: `builder` and `sge` are valid for the duration of `post_send`.
            unsafe { self.shared.qp.post_send(builder.as_raw_mut()) }.is_ok()
        };
        if posted {
            let mut drain_guard = InFlightGuard {
                qp: &self.shared.qp,
                healthy: &self.shared.healthy,
                completed: false,
            };
            let _ = self.send_poller.poll_one(self.timeout).await;
            drain_guard.completed = true;
        }
    }

    pub async fn send(&self, data: &[u8]) -> Result<(), RdmaError> {
        if data.len() > DEFAULT_CHANNEL_SLOT_SIZE {
            return Err(RdmaError::BufferTooSmall {
                capacity: DEFAULT_CHANNEL_SLOT_SIZE,
                needed: data.len(),
            });
        }

        let mut seq = self.send_lock.lock().await;
        self.flow_control.acquire_send_credit(self.timeout).await?;

        let (slot_idx, send_offset) = self.next_send_slot(&mut seq);
        let lkey = self.shared.lkey;

        {
            // SAFETY: `slot_idx < max_send_wr` and `data.len() <= DEFAULT_CHANNEL_SLOT_SIZE`,
            // serialized by `send_lock` so no other sender accesses this slot.
            let send_ptr = unsafe { self.shared.raw_buf.add(send_offset) };

            velda_core::buffer::slab::prefetch_nta_range(data.as_ptr(), data.len().min(256));
            // SAFETY: `send_ptr` points to a unique `DEFAULT_CHANNEL_SLOT_SIZE`-byte slot within `raw_buf`.
            let dst_slice = unsafe { std::slice::from_raw_parts_mut(send_ptr, data.len()) };
            velda_core::buffer::slab::copy_non_temporal(data, dst_slice);

            let sge = [ibv_sge {
                addr: send_ptr as u64,
                length: data.len() as u32,
                lkey,
            }];

            let pending_credits = self.flow_control.take_pending_replenishment();
            let mut builder = SendWrBuilder::send(slot_idx as u64, &sge, pending_credits, true);

            // SAFETY: `sge` references registered MR memory and stays valid across `post_send`.
            if let Err(e) = unsafe { self.shared.qp.post_send(builder.as_raw_mut()) } {
                self.flow_control.add_remote_credits(1, self.max_send_wr);
                self.shared.healthy.store(false, Ordering::Release);
                return Err(e);
            }
        }

        let mut in_flight = InFlightGuard {
            qp: &self.shared.qp,
            healthy: &self.shared.healthy,
            completed: false,
        };

        let wc = match self.send_poller.poll_one(self.timeout).await {
            Ok(wc) => wc,
            Err(e) => {
                self.flow_control.add_remote_credits(1, self.max_send_wr);
                self.shared.healthy.store(false, Ordering::Release);
                return Err(e);
            }
        };
        in_flight.completed = true;
        if wc.wr_id != slot_idx as u64 {
            tracing::warn!(
                expected = slot_idx,
                got = wc.wr_id,
                "Mismatched WR ID on Send CQ completion"
            );
        }
        self.drain_leftover_credits(&mut seq).await;
        Ok(())
    }

    pub async fn try_send_credits(&self) -> Result<(), RdmaError> {
        let pending_credits = self.flow_control.take_pending_replenishment();
        if pending_credits == 0 {
            return Ok(());
        }

        let mut seq = match self.send_lock.try_lock() {
            Ok(guard) => guard,
            Err(_) if pending_credits >= self.flow_control.replenish_threshold * 2 => {
                match tokio::time::timeout(Duration::from_millis(50), self.send_lock.lock()).await {
                    Ok(guard) => guard,
                    Err(_) => {
                        self.flow_control.add_pending_credits(pending_credits);
                        return Ok(());
                    }
                }
            }
            Err(_) => {
                self.flow_control.add_pending_credits(pending_credits);
                return Ok(());
            }
        };

        let mut wc_buf = [crate::ffi::ibv_wc::default(); 8];
        while let Ok(count) = self.shared.send_cq.poll(&mut wc_buf) {
            if count == 0 {
                break;
            }
        }

        let (slot_idx, send_offset) = self.next_send_slot(&mut seq);
        // SAFETY: `slot_idx < max_send_wr` so `send_offset` is within `raw_buf`.
        let send_ptr = unsafe { self.shared.raw_buf.add(send_offset) };
        let sge = [ibv_sge {
            addr: send_ptr as u64,
            length: 0,
            lkey: self.shared.lkey,
        }];

        let mut builder = SendWrBuilder::send(slot_idx as u64, &sge, pending_credits, true);
        // SAFETY: `builder` and `sge` remain valid for the duration of `post_send`.
        if let Err(e) = unsafe { self.shared.qp.post_send(builder.as_raw_mut()) } {
            self.flow_control.add_pending_credits(pending_credits);
            self.shared.healthy.store(false, Ordering::Release);
            return Err(e);
        }

        Ok(())
    }

    pub async fn send_registered(
        &self,
        addr: u64,
        length: u32,
        lkey: u32,
    ) -> Result<(), RdmaError> {
        let mut seq = self.send_lock.lock().await;
        self.flow_control.acquire_send_credit(self.timeout).await?;

        {
            let sge = [ibv_sge { addr, length, lkey }];
            let pending_credits = self.flow_control.take_pending_replenishment();
            let mut builder = SendWrBuilder::send(WR_ID_SEND, &sge, pending_credits, true);

            // SAFETY: Caller supplies a registered MR `addr`/`lkey` valid until send completion.
            if let Err(e) = unsafe { self.shared.qp.post_send(builder.as_raw_mut()) } {
                self.flow_control.add_remote_credits(1, self.max_send_wr);
                self.shared.healthy.store(false, Ordering::Release);
                return Err(e);
            }
        }

        let mut in_flight = InFlightGuard {
            qp: &self.shared.qp,
            healthy: &self.shared.healthy,
            completed: false,
        };

        if let Err(e) = self.send_poller.poll_one(self.timeout).await {
            self.flow_control.add_remote_credits(1, self.max_send_wr);
            self.shared.healthy.store(false, Ordering::Release);
            return Err(e);
        }
        in_flight.completed = true;
        self.drain_leftover_credits(&mut seq).await;
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<(), RdmaError> {
        let mut seq = self.send_lock.lock().await;
        let pending_credits = self.flow_control.take_pending_replenishment();
        let imm_data = RDMA_FLAG_EOF | (pending_credits & RDMA_CREDIT_MASK);

        let (slot_idx, send_offset) = self.next_send_slot(&mut seq);
        let post_res = {
            // SAFETY: `slot_idx < max_send_wr` so `send_offset` is within `raw_buf`.
            let send_ptr = unsafe { self.shared.raw_buf.add(send_offset) };
            let sge = [ibv_sge {
                addr: send_ptr as u64,
                length: 0,
                lkey: self.shared.lkey,
            }];
            let mut builder = SendWrBuilder::send(slot_idx as u64, &sge, imm_data, true);
            // SAFETY: `builder` and `sge` remain valid for the duration of `post_send`.
            unsafe { self.shared.qp.post_send(builder.as_raw_mut()) }
        };
        if let Err(e) = post_res {
            self.shared.healthy.store(false, Ordering::Release);
            return Err(e);
        }

        let mut in_flight = InFlightGuard {
            qp: &self.shared.qp,
            healthy: &self.shared.healthy,
            completed: false,
        };
        let res = self.send_poller.poll_one(self.timeout).await;
        in_flight.completed = true;
        res.map(|_| ())
    }

    pub async fn send_lease(
        &self,
        lease: &crate::pool::RdmaSlabLease,
        length: usize,
    ) -> Result<(), RdmaError> {
        if length > lease.len {
            return Err(RdmaError::BufferTooSmall {
                capacity: lease.len,
                needed: length,
            });
        }
        self.send_registered(lease.addr, length as u32, lease.lkey)
            .await
    }

    pub async fn rdma_write(
        &self,
        remote_addr: u64,
        rkey: u32,
        data: &[u8],
    ) -> Result<(), RdmaError> {
        if data.len() > DEFAULT_CHANNEL_SLOT_SIZE {
            return Err(RdmaError::BufferTooSmall {
                capacity: DEFAULT_CHANNEL_SLOT_SIZE,
                needed: data.len(),
            });
        }

        let mut seq = self.send_lock.lock().await;
        let (slot_idx, send_offset) = self.next_send_slot(&mut seq);
        let lkey = self.shared.lkey;

        {
            // SAFETY: `slot_idx < max_send_wr` and `data.len() <= DEFAULT_CHANNEL_SLOT_SIZE`,
            // serialized by `send_lock`; `builder` and `sge` live across `post_send`.
            unsafe {
                let send_ptr = self.shared.raw_buf.add(send_offset);
                velda_core::buffer::slab::prefetch_nta_range(data.as_ptr(), data.len().min(256));
                let dst_slice = std::slice::from_raw_parts_mut(send_ptr, data.len());
                velda_core::buffer::slab::copy_non_temporal(data, dst_slice);

                let sge = [ibv_sge {
                    addr: send_ptr as u64,
                    length: data.len() as u32,
                    lkey,
                }];

                let mut builder =
                    SendWrBuilder::rdma_write(slot_idx as u64, &sge, remote_addr, rkey, true);
                if let Err(e) = self.shared.qp.post_send(builder.as_raw_mut()) {
                    self.shared.healthy.store(false, Ordering::Release);
                    return Err(e);
                }
            }
        }

        let mut in_flight = InFlightGuard {
            qp: &self.shared.qp,
            healthy: &self.shared.healthy,
            completed: false,
        };

        if let Err(e) = self.send_poller.poll_one(self.timeout).await {
            self.shared.healthy.store(false, Ordering::Release);
            return Err(e);
        }
        in_flight.completed = true;
        Ok(())
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        self.shared.healthy.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn mark_broken(&self) {
        self.shared.healthy.store(false, Ordering::Release);
    }
}

pub struct HardwareReceiver {
    shared: Arc<HardwareChannelShared>,
    recv_poller: AdaptiveCqPoller,
    flow_control: Arc<CreditFlowControl>,
    recv_lock: AsyncMutex<()>,
    max_send_wr: u32,
    max_recv_wr: u32,
    credit_sender: Weak<HardwareSender>,
}

// SAFETY: `HardwareReceiver` serializes all recv-slot reads and RQ posts via `recv_lock`.
unsafe impl Send for HardwareReceiver {}
// SAFETY: All interior state is immutable, atomic, or guarded by `recv_lock`.
unsafe impl Sync for HardwareReceiver {}

impl HardwareReceiver {
    pub async fn recv(&self, timeout: Duration) -> Result<Bytes, RdmaError> {
        let _guard = self.recv_lock.lock().await;

        loop {
            let wc = match self.recv_poller.poll_one(timeout).await {
                Ok(wc) => wc,
                Err(e) => {
                    self.shared.healthy.store(false, Ordering::Release);
                    return Err(e);
                }
            };

            let slot_idx = (wc.wr_id as usize) % (self.max_recv_wr as usize);
            let rx_offset = (self.max_send_wr as usize + slot_idx) * DEFAULT_CHANNEL_SLOT_SIZE;
            // SAFETY: `slot_idx < max_recv_wr` so `rx_offset + DEFAULT_CHANNEL_SLOT_SIZE <= buf_len`.
            let rx_ptr = unsafe { self.shared.raw_buf.add(rx_offset) };

            let safe_len = (wc.byte_len as usize).min(DEFAULT_CHANNEL_SLOT_SIZE);
            velda_core::buffer::slab::prefetch_l3_range(rx_ptr, safe_len.min(256));

            let is_eof = if (wc.wc_flags & crate::ffi::IBV_WC_WITH_IMM) != 0 {
                let is_eof_frame = (wc.imm_data & RDMA_FLAG_EOF) != 0;
                let credits = wc.imm_data & RDMA_CREDIT_MASK;
                if credits > 0 {
                    self.flow_control
                        .add_remote_credits(credits, self.max_recv_wr);
                    tracing::trace!(credits, "Replenished remote send credits via imm_data");
                }
                is_eof_frame
            } else {
                false
            };

            let payload = if safe_len > 0 {
                // SAFETY: Completion arrived for this slot and `safe_len <= DEFAULT_CHANNEL_SLOT_SIZE`;
                // slot is not re-posted to RQ until after this copy completes.
                let rx_slice = unsafe { std::slice::from_raw_parts(rx_ptr, safe_len) };
                Bytes::copy_from_slice(rx_slice)
            } else {
                Bytes::new()
            };

            {
                let sge = [ibv_sge {
                    addr: rx_ptr as u64,
                    length: DEFAULT_CHANNEL_SLOT_SIZE as u32,
                    lkey: self.shared.lkey,
                }];
                let mut rwr = build_recv_wr(slot_idx as u64, &sge);
                // SAFETY: `sge` points to this registered recv slot and lives across `post_recv`.
                if let Err(e) = unsafe { self.shared.qp.post_recv(&mut rwr) } {
                    self.shared.healthy.store(false, Ordering::Release);
                    tracing::error!(
                        slot = slot_idx,
                        error = %e,
                        "Failed to re-post receive buffer to RDMA RQ"
                    );
                }
            }

            if safe_len > 0 {
                if self.flow_control.on_recv_consumed()
                    && let Some(sender) = self.credit_sender.upgrade()
                {
                    let _ = sender.try_send_credits().await;
                }
                return Ok(payload);
            }
            if is_eof {
                tracing::debug!("Received clean RDMA EOF shutdown frame from peer");
                return Ok(Bytes::new());
            }
            tracing::trace!("Received pure RDMA flow-control credit update frame");
        }
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        self.shared.healthy.load(Ordering::Acquire)
    }

    #[inline(always)]
    pub fn mark_broken(&self) {
        self.shared.healthy.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
pub struct HardwareChannel {
    pub sender: Arc<HardwareSender>,
    pub receiver: Arc<HardwareReceiver>,
}

impl HardwareChannel {
    pub fn new(
        qp: Arc<QueuePair>,
        send_cq: Arc<CompletionQueue>,
        recv_cq: Arc<CompletionQueue>,
        pd: Arc<ProtectionDomain>,
        config: &RdmaConfig,
    ) -> Result<Self, RdmaError> {
        if config.max_send_wr == 0 || config.max_recv_wr == 0 {
            return Err(RdmaError::Config(
                "RDMA max_send_wr and max_recv_wr must be greater than zero".into(),
            ));
        }
        if config.initial_credits > config.max_recv_wr {
            return Err(RdmaError::Config(
                "initial_credits cannot exceed max_recv_wr".into(),
            ));
        }

        let send_poller = AdaptiveCqPoller::new(send_cq.clone(), config.poll_spin_count)?;
        let recv_poller = AdaptiveCqPoller::new(recv_cq.clone(), config.poll_spin_count)?;
        let flow_control = Arc::new(CreditFlowControl::new(config.initial_credits));

        let total_slots = (config.max_send_wr as usize)
            .checked_add(config.max_recv_wr as usize)
            .ok_or_else(|| RdmaError::Config("Total WR slot count overflow".into()))?;
        let total_bytes = total_slots
            .checked_mul(DEFAULT_CHANNEL_SLOT_SIZE)
            .ok_or_else(|| RdmaError::Config("Buffer size overflow".into()))?;

        let mut host_buf = vec![0u8; total_bytes].into_boxed_slice();
        let mr = MemoryRegion::register_slice(pd, &mut host_buf)?;
        let lkey = mr.lkey();
        let buf_len = host_buf.len();
        let raw_buf = Box::into_raw(host_buf) as *mut u8;

        let shared = Arc::new(HardwareChannelShared {
            qp: qp.clone(),
            send_cq,
            _recv_cq: recv_cq,
            mr: Some(mr),
            raw_buf,
            buf_len,
            lkey,
            healthy: AtomicBool::new(true),
        });

        for i in 0..config.initial_credits as usize {
            let offset = (config.max_send_wr as usize + i) * DEFAULT_CHANNEL_SLOT_SIZE;
            // SAFETY: `i < initial_credits <= max_recv_wr` so `offset + DEFAULT_CHANNEL_SLOT_SIZE <= buf_len`.
            let recv_ptr = unsafe { raw_buf.add(offset) };
            let sge = [ibv_sge {
                addr: recv_ptr as u64,
                length: DEFAULT_CHANNEL_SLOT_SIZE as u32,
                lkey,
            }];

            let mut rwr = build_recv_wr(i as u64, &sge);
            // SAFETY: `rwr` and `sge` reference registered MR memory and stay valid across `post_recv`.
            unsafe { qp.post_recv(&mut rwr) }?;
        }

        let sender = Arc::new(HardwareSender {
            shared: shared.clone(),
            send_poller,
            flow_control: flow_control.clone(),
            send_lock: AsyncMutex::new(0),
            max_send_wr: config.max_send_wr,
            timeout: Duration::from_millis(config.timeout_ms),
        });

        let receiver = Arc::new(HardwareReceiver {
            shared,
            recv_poller,
            flow_control,
            recv_lock: AsyncMutex::new(()),
            max_send_wr: config.max_send_wr,
            max_recv_wr: config.max_recv_wr,
            credit_sender: Arc::downgrade(&sender),
        });

        Ok(Self { sender, receiver })
    }

    pub fn split(&self) -> (Arc<HardwareSender>, Arc<HardwareReceiver>) {
        (self.sender.clone(), self.receiver.clone())
    }

    pub fn into_split(self) -> (Arc<HardwareSender>, Arc<HardwareReceiver>) {
        (self.sender, self.receiver)
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        self.sender.is_healthy() && self.receiver.is_healthy()
    }

    #[inline(always)]
    pub fn mark_broken(&self) {
        self.sender.mark_broken();
        self.receiver.mark_broken();
    }
}
