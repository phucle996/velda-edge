use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;

use crate::error::RdmaError;
use crate::ffi::{IBV_WC_SUCCESS, ibv_wc};
use crate::verbs::cq::CompletionQueue;

pub(crate) struct AdaptiveCqPoller {
    cq: Arc<CompletionQueue>,
    spin_count: u32,
    async_fd: Option<AsyncFd<std::os::fd::RawFd>>,
}

impl AdaptiveCqPoller {
    pub(crate) fn new(cq: Arc<CompletionQueue>, spin_count: u32) -> Result<Self, RdmaError> {
        let async_fd = match cq.channel_fd() {
            // SAFETY: The RDMA completion queue channel fd remains valid and open for the lifetime of `cq`.
            Some(fd) => match unsafe { AsyncFd::register(fd) } {
                Ok(afd) => Some(afd),
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to register CQ event channel with Tokio AsyncFd; falling back to busy-poll only");
                    None
                }
            },
            None => None,
        };

        Ok(Self {
            cq,
            spin_count,
            async_fd,
        })
    }

    #[inline]
    fn poll_once(&self, wc_buf: &mut [ibv_wc; 1]) -> Result<Option<ibv_wc>, RdmaError> {
        if self.cq.poll(wc_buf)? == 0 {
            return Ok(None);
        }
        let wc = wc_buf[0];
        if wc.status != IBV_WC_SUCCESS {
            return Err(RdmaError::wc_failed(wc.status));
        }
        Ok(Some(wc))
    }

    pub(crate) async fn poll_one(&self, timeout: Duration) -> Result<ibv_wc, RdmaError> {
        let mut wc_buf = [ibv_wc::default(); 1];

        for _ in 0..self.spin_count {
            if let Some(wc) = self.poll_once(&mut wc_buf)? {
                return Ok(wc);
            }
            std::hint::spin_loop();
        }

        let Some(async_fd) = &self.async_fd else {
            let deadline = tokio::time::Instant::now() + timeout;
            while tokio::time::Instant::now() < deadline {
                if let Some(wc) = self.poll_once(&mut wc_buf)? {
                    return Ok(wc);
                }
                tokio::time::sleep(Duration::from_micros(50)).await;
            }
            return Err(RdmaError::Timeout("CQ polling timed out".into()));
        };

        let timeout_fut = tokio::time::sleep(timeout);
        tokio::pin!(timeout_fut);

        loop {
            self.cq.req_notify(false)?;
            if let Some(wc) = self.poll_once(&mut wc_buf)? {
                return Ok(wc);
            }

            let mut guard = tokio::select! {
                biased;
                _ = &mut timeout_fut => {
                    return Err(RdmaError::Timeout("CQ event notification timed out".into()));
                }
                res = async_fd.readable() => res.map_err(RdmaError::Io)?,
            };

            if let Err(e) = self.cq.get_and_ack_event() {
                tracing::trace!(error = %e, "CQ get_and_ack_event returned error");
            }
            guard.clear_ready();

            if let Some(wc) = self.poll_once(&mut wc_buf)? {
                return Ok(wc);
            }
        }
    }
}
