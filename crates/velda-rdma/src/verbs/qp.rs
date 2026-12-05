use std::os::raw::c_int;
use std::sync::Arc;

use crate::error::RdmaError;
use crate::ffi::{
    IBV_ACCESS_LOCAL_WRITE, IBV_MTU_1024, IBV_QP_ACCESS_FLAGS, IBV_QP_AV, IBV_QP_DEST_QPN,
    IBV_QP_MAX_DEST_RD_ATOMIC, IBV_QP_MAX_QP_RD_ATOMIC, IBV_QP_MIN_RNR_TIMER, IBV_QP_PATH_MTU,
    IBV_QP_PKEY_INDEX, IBV_QP_PORT, IBV_QP_RETRY_CNT, IBV_QP_RNR_RETRY, IBV_QP_RQ_PSN,
    IBV_QP_SQ_PSN, IBV_QP_STATE, IBV_QP_TIMEOUT, IBV_QPS_ERR, IBV_QPS_INIT, IBV_QPS_RESET,
    IBV_QPS_RTR, IBV_QPS_RTS, IBV_QPT_RC, IbvLib, get_ibv_lib, ibv_gid, ibv_qp, ibv_qp_attr,
    ibv_qp_cap, ibv_qp_init_attr, ibv_recv_wr, ibv_send_wr,
};
use crate::verbs::cq::CompletionQueue;
use crate::verbs::pd::ProtectionDomain;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QpAddress {
    pub qpn: u32,
    pub psn: u32,
    pub lid: u16,
    pub gid: ibv_gid,
}

pub struct QueuePair {
    raw: *mut ibv_qp,
    qp_num: u32,
    _pd: Arc<ProtectionDomain>,
    _send_cq: Arc<CompletionQueue>,
    _recv_cq: Arc<CompletionQueue>,
    lib: &'static IbvLib,
}

// SAFETY: libibverbs `ibv_qp` handles are safe to transfer across threads; PD/CQs stay alive via `Arc`.
unsafe impl Send for QueuePair {}
// SAFETY: libibverbs QP operations are internally locked by the provider driver.
unsafe impl Sync for QueuePair {}

impl QueuePair {
    pub fn new(
        pd: Arc<ProtectionDomain>,
        send_cq: Arc<CompletionQueue>,
        recv_cq: Arc<CompletionQueue>,
        max_send_wr: u32,
        max_recv_wr: u32,
        max_sge: u32,
    ) -> Result<Arc<Self>, RdmaError> {
        let lib =
            get_ibv_lib().ok_or_else(|| RdmaError::Library("libibverbs not loaded".into()))?;

        let mut init_attr = ibv_qp_init_attr {
            qp_context: std::ptr::null_mut(),
            send_cq: send_cq.raw(),
            recv_cq: recv_cq.raw(),
            srq: std::ptr::null_mut(),
            cap: ibv_qp_cap {
                max_send_wr,
                max_recv_wr,
                max_send_sge: max_sge,
                max_recv_sge: max_sge,
                max_inline_data: 64,
            },
            qp_type: IBV_QPT_RC,
            sq_sig_all: 1,
        };

        // SAFETY: `pd`, `send_cq`, and `recv_cq` handles are valid and belong to the same context.
        let qp_ptr = unsafe { (lib.create_qp)(pd.raw(), &mut init_attr) };
        if qp_ptr.is_null() {
            return Err(RdmaError::Verbs(
                "Failed to create Queue Pair (ibv_create_qp)".into(),
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
            ));
        }

        // SAFETY: `qp_ptr` is non-null and initialized by `ibv_create_qp`.
        let qp_num = unsafe { (*qp_ptr).qp_num };

        Ok(Arc::new(Self {
            raw: qp_ptr,
            qp_num,
            _pd: pd,
            _send_cq: send_cq,
            _recv_cq: recv_cq,
            lib,
        }))
    }

    pub fn new_single_cq(
        pd: Arc<ProtectionDomain>,
        cq: Arc<CompletionQueue>,
        max_send_wr: u32,
        max_recv_wr: u32,
        max_sge: u32,
    ) -> Result<Arc<Self>, RdmaError> {
        Self::new(pd, cq.clone(), cq, max_send_wr, max_recv_wr, max_sge)
    }

    #[inline(always)]
    pub fn qp_num(&self) -> u32 {
        self.qp_num
    }

    pub fn to_init(&self, port: u8) -> Result<(), RdmaError> {
        self.to_init_with_access(port, IBV_ACCESS_LOCAL_WRITE)
    }

    pub fn to_init_with_access(&self, port: u8, access_flags: u32) -> Result<(), RdmaError> {
        // SAFETY: `ibv_qp_attr` is a plain C POD struct where all-zeros is valid.
        let mut attr = ibv_qp_attr {
            qp_state: IBV_QPS_INIT,
            pkey_index: 0,
            port_num: port,
            qp_access_flags: access_flags,
            ..unsafe { std::mem::zeroed() }
        };

        let mask = (IBV_QP_STATE | IBV_QP_PKEY_INDEX | IBV_QP_PORT | IBV_QP_ACCESS_FLAGS) as c_int;
        // SAFETY: `self.raw` is a valid QP handle and `attr` is initialized for all bits in `mask`.
        let ret = unsafe { (self.lib.modify_qp)(self.raw, &mut attr, mask) };

        if ret != 0 {
            return Err(RdmaError::StateTransition {
                from: "RESET",
                to: "INIT",
                reason: format!("ibv_modify_qp returned {ret}"),
            });
        }
        Ok(())
    }

    pub fn to_error(&self) -> Result<(), RdmaError> {
        // SAFETY: `ibv_qp_attr` is a plain C POD struct where all-zeros is valid.
        let mut attr: ibv_qp_attr = unsafe { std::mem::zeroed() };
        attr.qp_state = IBV_QPS_ERR;
        let mask = IBV_QP_STATE as c_int;
        // SAFETY: `self.raw` is a valid QP handle and `attr.qp_state` is initialized.
        let ret = unsafe { (self.lib.modify_qp)(self.raw, &mut attr, mask) };
        if ret != 0 {
            Err(RdmaError::StateTransition {
                from: "ACTIVE",
                to: "ERR",
                reason: format!("ibv_modify_qp returned {ret}"),
            })
        } else {
            Ok(())
        }
    }

    pub fn to_reset(&self) -> Result<(), RdmaError> {
        // SAFETY: `ibv_qp_attr` is a plain C POD struct where all-zeros is valid.
        let mut attr: ibv_qp_attr = unsafe { std::mem::zeroed() };
        attr.qp_state = IBV_QPS_RESET;
        let mask = IBV_QP_STATE as c_int;
        // SAFETY: `self.raw` is a valid QP handle and `attr.qp_state` is initialized.
        let ret = unsafe { (self.lib.modify_qp)(self.raw, &mut attr, mask) };
        if ret != 0 {
            Err(RdmaError::StateTransition {
                from: "ACTIVE",
                to: "RESET",
                reason: format!("ibv_modify_qp returned {ret}"),
            })
        } else {
            Ok(())
        }
    }

    pub fn to_rtr(
        &self,
        dest: &QpAddress,
        port: u8,
        gid_index: u8,
        mtu: Option<u32>,
    ) -> Result<(), RdmaError> {
        // SAFETY: `ibv_qp_attr` is a plain C POD struct where all-zeros is valid.
        let mut attr: ibv_qp_attr = unsafe { std::mem::zeroed() };
        attr.qp_state = IBV_QPS_RTR;
        attr.path_mtu = mtu.unwrap_or(IBV_MTU_1024);
        attr.dest_qp_num = dest.qpn;
        attr.rq_psn = dest.psn;
        attr.max_dest_rd_atomic = 1;
        attr.min_rnr_timer = 12;

        attr.ah_attr.dlid = dest.lid;
        attr.ah_attr.sl = 0;
        attr.ah_attr.src_path_bits = 0;
        attr.ah_attr.static_rate = 0;
        attr.ah_attr.is_global = 1;
        attr.ah_attr.port_num = port;

        attr.ah_attr.grh.dgid = dest.gid;
        attr.ah_attr.grh.flow_label = 0;
        attr.ah_attr.grh.sgid_index = gid_index;
        attr.ah_attr.grh.hop_limit = 255;
        attr.ah_attr.grh.traffic_class = 0;

        let mask = (IBV_QP_STATE
            | IBV_QP_AV
            | IBV_QP_PATH_MTU
            | IBV_QP_DEST_QPN
            | IBV_QP_RQ_PSN
            | IBV_QP_MAX_DEST_RD_ATOMIC
            | IBV_QP_MIN_RNR_TIMER) as c_int;

        // SAFETY: `self.raw` is a valid QP handle and `attr` is populated for all bits in `mask`.
        let ret = unsafe { (self.lib.modify_qp)(self.raw, &mut attr, mask) };
        if ret != 0 {
            return Err(RdmaError::StateTransition {
                from: "INIT",
                to: "RTR",
                reason: format!("ibv_modify_qp returned {ret}"),
            });
        }
        Ok(())
    }

    pub fn to_rts(
        &self,
        sq_psn: u32,
        timeout: u8,
        retry_cnt: u8,
        rnr_retry: u8,
    ) -> Result<(), RdmaError> {
        // SAFETY: `ibv_qp_attr` is a plain C POD struct where all-zeros is valid.
        let mut attr: ibv_qp_attr = unsafe { std::mem::zeroed() };
        attr.qp_state = IBV_QPS_RTS;
        attr.sq_psn = sq_psn;
        attr.timeout = timeout;
        attr.retry_cnt = retry_cnt;
        attr.rnr_retry = rnr_retry;
        attr.max_rd_atomic = 1;

        let mask = (IBV_QP_STATE
            | IBV_QP_TIMEOUT
            | IBV_QP_RETRY_CNT
            | IBV_QP_RNR_RETRY
            | IBV_QP_SQ_PSN
            | IBV_QP_MAX_QP_RD_ATOMIC) as c_int;

        // SAFETY: `self.raw` is a valid QP handle and `attr` is populated for all bits in `mask`.
        let ret = unsafe { (self.lib.modify_qp)(self.raw, &mut attr, mask) };
        if ret != 0 {
            return Err(RdmaError::StateTransition {
                from: "RTR",
                to: "RTS",
                reason: format!("ibv_modify_qp returned {ret}"),
            });
        }
        Ok(())
    }

    /// # Safety
    /// `wr` and its SGE buffers must remain valid and registered until completion or QP reset.
    #[inline(always)]
    pub unsafe fn post_send(&self, wr: *mut ibv_send_wr) -> Result<(), RdmaError> {
        let mut bad_wr = std::ptr::null_mut();
        // SAFETY: Caller guarantees `wr` and its SGE list are valid and reference registered memory.
        let ret = unsafe { crate::ffi::ibv_post_send(self.raw, wr, &mut bad_wr) };
        if ret != 0 {
            Err(RdmaError::Verbs(
                "Failed to post Send WR (ibv_post_send)".into(),
                ret,
            ))
        } else {
            Ok(())
        }
    }

    /// # Safety
    /// `wr` and its SGE buffers must remain valid and registered until completion or QP reset.
    #[inline(always)]
    pub unsafe fn post_recv(&self, wr: *mut ibv_recv_wr) -> Result<(), RdmaError> {
        let mut bad_wr = std::ptr::null_mut();
        // SAFETY: Caller guarantees `wr` and its SGE list are valid and reference registered memory.
        let ret = unsafe { crate::ffi::ibv_post_recv(self.raw, wr, &mut bad_wr) };
        if ret != 0 {
            Err(RdmaError::Verbs(
                "Failed to post Recv WR (ibv_post_recv)".into(),
                ret,
            ))
        } else {
            Ok(())
        }
    }
}

impl Drop for QueuePair {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` is owned by `self` and destroyed before `_pd`, `_send_cq`, and `_recv_cq`.
            unsafe { (self.lib.destroy_qp)(self.raw) };
        }
    }
}
