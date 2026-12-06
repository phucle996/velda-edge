use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;

use crate::channel::hardware::{HardwareChannel, HardwareReceiver, HardwareSender};
use crate::channel::stream::RdmaStream;
use crate::error::RdmaError;
use crate::mock::{MockChannel, MockReceiver, MockSender};

#[derive(Clone)]
pub enum RdmaSender {
    Hardware(Arc<HardwareSender>),
    Mock(MockSender),
}

impl RdmaSender {
    pub async fn send(&self, data: &[u8]) -> Result<(), RdmaError> {
        match self {
            Self::Hardware(hw) => hw.send(data).await,
            Self::Mock(mock) => mock.send(Bytes::copy_from_slice(data), None).await,
        }
    }

    pub async fn send_registered(
        &self,
        addr: u64,
        length: u32,
        lkey: u32,
    ) -> Result<(), RdmaError> {
        match self {
            Self::Hardware(hw) => hw.send_registered(addr, length, lkey).await,
            Self::Mock(mock) => mock.send_registered(addr, length, lkey).await,
        }
    }

    pub async fn send_lease(
        &self,
        lease: &crate::pool::RdmaSlabLease,
        length: usize,
    ) -> Result<(), RdmaError> {
        match self {
            Self::Hardware(hw) => hw.send_lease(lease, length).await,
            Self::Mock(mock) => mock.send_lease(lease, length).await,
        }
    }

    pub async fn rdma_write(
        &self,
        remote_addr: u64,
        rkey: u32,
        data: &[u8],
    ) -> Result<(), RdmaError> {
        match self {
            Self::Hardware(hw) => hw.rdma_write(remote_addr, rkey, data).await,
            Self::Mock(mock) => {
                mock.rdma_write(remote_addr, rkey, Bytes::copy_from_slice(data), None)
                    .await
            }
        }
    }

    pub async fn shutdown(&self) -> Result<(), RdmaError> {
        match self {
            Self::Hardware(hw) => hw.shutdown().await,
            Self::Mock(mock) => mock.shutdown().await,
        }
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        match self {
            Self::Hardware(hw) => hw.is_healthy(),
            Self::Mock(mock) => mock.is_healthy(),
        }
    }

    #[inline(always)]
    pub fn mark_broken(&self) {
        match self {
            Self::Hardware(hw) => hw.mark_broken(),
            Self::Mock(mock) => mock.mark_broken(),
        }
    }
}

#[derive(Clone)]
pub enum RdmaReceiver {
    Hardware(Arc<HardwareReceiver>),
    Mock(Arc<MockReceiver>),
}

impl RdmaReceiver {
    pub async fn recv(&self, timeout: Duration) -> Result<Bytes, RdmaError> {
        match self {
            Self::Hardware(hw) => hw.recv(timeout).await,
            Self::Mock(mock) => {
                let msg = mock.recv(timeout).await?;
                Ok(msg.payload)
            }
        }
    }

    #[inline(always)]
    pub fn is_healthy(&self) -> bool {
        match self {
            Self::Hardware(hw) => hw.is_healthy(),
            Self::Mock(mock) => mock.is_healthy(),
        }
    }

    #[inline(always)]
    pub fn mark_broken(&self) {
        match self {
            Self::Hardware(hw) => hw.mark_broken(),
            Self::Mock(mock) => mock.mark_broken(),
        }
    }
}

#[derive(Clone)]
pub struct RdmaChannel {
    pub sender: RdmaSender,
    pub receiver: RdmaReceiver,
}

impl RdmaChannel {
    pub fn new(sender: RdmaSender, receiver: RdmaReceiver) -> Self {
        Self { sender, receiver }
    }

    pub fn from_hardware(hw: HardwareChannel) -> Self {
        let (s, r) = hw.into_split();
        Self {
            sender: RdmaSender::Hardware(s),
            receiver: RdmaReceiver::Hardware(r),
        }
    }

    pub fn from_mock(mock: MockChannel) -> Self {
        let (s, r) = mock.into_split();
        Self {
            sender: RdmaSender::Mock(s),
            receiver: RdmaReceiver::Mock(r),
        }
    }

    pub fn split(&self) -> (RdmaSender, RdmaReceiver) {
        (self.sender.clone(), self.receiver.clone())
    }

    pub fn into_split(self) -> (RdmaSender, RdmaReceiver) {
        (self.sender, self.receiver)
    }

    pub fn into_stream(self) -> RdmaStream {
        RdmaStream::new(self)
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
