use crate::channel::receiver::{XdpReadHalf, XdpReceiver};
use crate::channel::sender::{XdpSender, XdpWriteHalf};
use crate::error::Result;
use crate::pool::XdpSlabLease;

pub struct XdpStream {
    receiver: XdpReceiver,
    sender: XdpSender,
}

impl XdpStream {
    pub fn new(receiver: XdpReceiver, sender: XdpSender) -> Self {
        Self { receiver, sender }
    }

    #[inline]
    pub fn recv_batch(&mut self, out: &mut Vec<XdpSlabLease>) -> Result<usize> {
        self.receiver.recv_batch(out)
    }

    #[inline]
    pub fn send_batch(&mut self, slabs: &[XdpSlabLease]) -> usize {
        self.sender.send_batch(slabs)
    }

    #[inline]
    pub fn reclaim_and_refill(&mut self) -> usize {
        self.sender.reclaim_and_refill()
    }

    pub fn into_split(self) -> (XdpReadHalf, XdpWriteHalf) {
        (
            XdpReadHalf::new(self.receiver),
            XdpWriteHalf::new(self.sender),
        )
    }
}
