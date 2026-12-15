use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::Arc;

use crate::bpf::programs::build_sockmap_verdict_prog;
use crate::bpf::sys::{
    bpf_map_create, bpf_map_delete_elem, bpf_map_update_elem, bpf_prog_attach, bpf_prog_detach,
    bpf_prog_load, read_percpu_u64_sum, socket_cookie,
};
use crate::error::Result;
use crate::ffi::{
    BPF_ANY, BPF_MAP_TYPE_PERCPU_ARRAY, BPF_MAP_TYPE_SOCKHASH, BPF_PROG_TYPE_SK_SKB,
    BPF_SK_SKB_STREAM_VERDICT,
};

#[derive(Debug)]
pub struct BpfSockMap {
    sockhash_fd: Option<OwnedFd>,
    stats_fd: Option<OwnedFd>,
    prog_fd: Option<OwnedFd>,
    raw_map_fd: RawFd,
    max_entries: u32,
}

impl BpfSockMap {
    pub fn new(max_entries: u32) -> Self {
        Self {
            sockhash_fd: None,
            stats_fd: None,
            prog_fd: None,
            raw_map_fd: -1,
            max_entries,
        }
    }

    pub fn create_kernel(max_entries: u32) -> Result<Arc<Self>> {
        let max_entries = max_entries.max(64);
        let sockhash_fd = bpf_map_create(
            BPF_MAP_TYPE_SOCKHASH,
            std::mem::size_of::<u64>() as u32,
            std::mem::size_of::<u32>() as u32,
            max_entries,
            0,
        )?;
        let stats_fd = bpf_map_create(
            BPF_MAP_TYPE_PERCPU_ARRAY,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u64>() as u32,
            1,
            0,
        )?;
        let insns = build_sockmap_verdict_prog(sockhash_fd.as_raw_fd(), stats_fd.as_raw_fd());
        let prog_fd = bpf_prog_load("velda_sockmap", "sockhash", BPF_PROG_TYPE_SK_SKB, 0, &insns)?;
        bpf_prog_attach(
            sockhash_fd.as_raw_fd(),
            prog_fd.as_raw_fd(),
            BPF_SK_SKB_STREAM_VERDICT,
            0,
        )?;
        let raw_map_fd = sockhash_fd.as_raw_fd();
        Ok(Arc::new(Self {
            sockhash_fd: Some(sockhash_fd),
            stats_fd: Some(stats_fd),
            prog_fd: Some(prog_fd),
            raw_map_fd,
            max_entries,
        }))
    }

    pub fn from_fd(map_fd: RawFd, max_entries: u32) -> Self {
        Self {
            sockhash_fd: None,
            stats_fd: None,
            prog_fd: None,
            raw_map_fd: map_fd,
            max_entries,
        }
    }

    #[inline]
    pub fn max_entries(&self) -> u32 {
        self.max_entries
    }

    #[inline]
    pub fn is_kernel_backed(&self) -> bool {
        self.raw_map_fd >= 0
    }

    pub fn splice_sockets(&self, downstream_fd: RawFd, upstream_fd: RawFd) -> Result<()> {
        if self.raw_map_fd < 0 {
            return Ok(());
        }
        let c_down = socket_cookie(downstream_fd)?;
        let c_up = socket_cookie(upstream_fd)?;
        let down_u32 = downstream_fd as u32;
        let up_u32 = upstream_fd as u32;
        bpf_map_update_elem(
            self.raw_map_fd,
            (&raw const c_down).cast::<u8>(),
            (&raw const up_u32).cast::<u8>(),
            BPF_ANY,
        )?;
        if let Err(err) = bpf_map_update_elem(
            self.raw_map_fd,
            (&raw const c_up).cast::<u8>(),
            (&raw const down_u32).cast::<u8>(),
            BPF_ANY,
        ) {
            let _ = bpf_map_delete_elem(self.raw_map_fd, (&raw const c_down).cast::<u8>());
            return Err(err);
        }
        Ok(())
    }

    pub fn splice_pair(
        self: &Arc<Self>,
        downstream_fd: RawFd,
        upstream_fd: RawFd,
    ) -> Result<SockmapSpliceGuard> {
        let c_down = socket_cookie(downstream_fd)?;
        let c_up = socket_cookie(upstream_fd)?;
        let down_u32 = downstream_fd as u32;
        let up_u32 = upstream_fd as u32;
        bpf_map_update_elem(
            self.raw_map_fd,
            (&raw const c_down).cast::<u8>(),
            (&raw const up_u32).cast::<u8>(),
            BPF_ANY,
        )?;
        if let Err(err) = bpf_map_update_elem(
            self.raw_map_fd,
            (&raw const c_up).cast::<u8>(),
            (&raw const down_u32).cast::<u8>(),
            BPF_ANY,
        ) {
            let _ = bpf_map_delete_elem(self.raw_map_fd, (&raw const c_down).cast::<u8>());
            return Err(err);
        }
        Ok(SockmapSpliceGuard {
            map: Arc::clone(self),
            c_down,
            c_up,
        })
    }

    pub fn redirect_count(&self) -> u64 {
        self.stats_fd
            .as_ref()
            .and_then(|fd| read_percpu_u64_sum(fd.as_raw_fd(), 0).ok())
            .unwrap_or(0)
    }
}

impl Drop for BpfSockMap {
    fn drop(&mut self) {
        if let (Some(map_fd), Some(prog_fd)) = (&self.sockhash_fd, &self.prog_fd) {
            let _ = bpf_prog_detach(
                map_fd.as_raw_fd(),
                prog_fd.as_raw_fd(),
                BPF_SK_SKB_STREAM_VERDICT,
            );
        }
    }
}

pub struct SockmapSpliceGuard {
    map: Arc<BpfSockMap>,
    c_down: u64,
    c_up: u64,
}

impl Drop for SockmapSpliceGuard {
    fn drop(&mut self) {
        if self.map.raw_map_fd >= 0 {
            let _ = bpf_map_delete_elem(self.map.raw_map_fd, (&raw const self.c_down).cast::<u8>());
            let _ = bpf_map_delete_elem(self.map.raw_map_fd, (&raw const self.c_up).cast::<u8>());
        }
    }
}
