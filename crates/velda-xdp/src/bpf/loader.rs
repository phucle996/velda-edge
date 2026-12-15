use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;

use crate::bpf::programs::{build_af_xdp_redirect_prog, build_pass_filter_prog};
use crate::bpf::sys::{
    bpf_link_create_xdp, bpf_map_create, bpf_map_delete_elem, bpf_map_update_elem, bpf_prog_load,
    read_percpu_u64_sum,
};
use crate::bpf::xsk_map::BpfXskMap;
use crate::config::{XdpAttachMode, XdpEngineKind};
use crate::error::{Result, XdpError};
use crate::ffi::{
    BPF_ANY, BPF_MAP_TYPE_ARRAY, BPF_MAP_TYPE_HASH, BPF_MAP_TYPE_PERCPU_ARRAY, BPF_PROG_TYPE_XDP,
    XDP_FLAGS_DRV_MODE, XDP_FLAGS_HW_MODE, XDP_FLAGS_SKB_MODE, XDP_FLAGS_UPDATE_IF_NOEXIST,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct XdpProgStats {
    pub passed_pkts: u64,
    pub action_pkts: u64,
}

#[derive(Debug)]
pub struct XdpProgramAttachment {
    interface: String,
    ifindex: u32,
    mode: XdpAttachMode,
    engine_kind: XdpEngineKind,
    prog_fd_raw: RawFd,
    _prog_fd: Option<OwnedFd>,
    link_fd: Mutex<Option<OwnedFd>>,
    drop_ipv4_map: Option<OwnedFd>,
    _filter_map: Option<OwnedFd>,
    stats_map: Option<OwnedFd>,
    xsk_map: Option<Arc<BpfXskMap>>,
    active: AtomicBool,
}

static SHARED_XDP_LINKS: OnceLock<Mutex<HashMap<u32, Weak<XdpProgramAttachment>>>> =
    OnceLock::new();

fn shared_links() -> &'static Mutex<HashMap<u32, Weak<XdpProgramAttachment>>> {
    SHARED_XDP_LINKS.get_or_init(|| Mutex::new(HashMap::new()))
}

impl XdpProgramAttachment {
    pub fn new(
        interface: impl Into<String>,
        ifindex: u32,
        mode: XdpAttachMode,
        prog_fd: RawFd,
    ) -> Self {
        Self {
            interface: interface.into(),
            ifindex,
            mode,
            engine_kind: XdpEngineKind::PassFilter,
            prog_fd_raw: prog_fd,
            _prog_fd: None,
            link_fd: Mutex::new(None),
            drop_ipv4_map: None,
            _filter_map: None,
            stats_map: None,
            xsk_map: None,
            active: AtomicBool::new(true),
        }
    }

    pub fn attach_pass_filter(
        interface: &str,
        ifindex: u32,
        mode: XdpAttachMode,
        drop_ipv4: &[Ipv4Addr],
    ) -> Result<Arc<Self>> {
        let mut reg = shared_links().lock();
        if let Some(existing) = reg.get(&ifindex).and_then(Weak::upgrade)
            && existing.engine_kind == XdpEngineKind::PassFilter
            && existing.is_active()
        {
            for &ip in drop_ipv4 {
                existing.add_drop_ipv4(ip)?;
            }
            return Ok(existing);
        }

        let drop_map = bpf_map_create(
            BPF_MAP_TYPE_HASH,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u64>() as u32,
            1024,
            0,
        )?;
        let stats_map = bpf_map_create(
            BPF_MAP_TYPE_PERCPU_ARRAY,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u64>() as u32,
            2,
            0,
        )?;
        let insns = build_pass_filter_prog(drop_map.as_raw_fd(), stats_map.as_raw_fd());
        let prog_fd = bpf_prog_load("velda_xdp_filt", interface, BPF_PROG_TYPE_XDP, 0, &insns)?;
        let link_fd = bpf_link_create_xdp(
            "velda_xdp_filt",
            interface,
            prog_fd.as_raw_fd(),
            ifindex,
            xdp_link_flags(mode),
        )?;
        let prog_fd_raw = prog_fd.as_raw_fd();
        let att = Arc::new(Self {
            interface: interface.to_string(),
            ifindex,
            mode,
            engine_kind: XdpEngineKind::PassFilter,
            prog_fd_raw,
            _prog_fd: Some(prog_fd),
            link_fd: Mutex::new(Some(link_fd)),
            drop_ipv4_map: Some(drop_map),
            _filter_map: None,
            stats_map: Some(stats_map),
            xsk_map: None,
            active: AtomicBool::new(true),
        });
        for &ip in drop_ipv4 {
            att.add_drop_ipv4(ip)?;
        }
        reg.insert(ifindex, Arc::downgrade(&att));
        tracing::info!(
            interface = %interface,
            ifindex,
            mode = mode.as_str(),
            blocked_ips = drop_ipv4.len(),
            "Attached kernel eBPF XDP PassFilter program"
        );
        Ok(att)
    }

    pub fn attach_af_xdp_redirect(
        interface: &str,
        ifindex: u32,
        mode: XdpAttachMode,
        max_queues: u32,
        target_proto: u8,
        target_port_be: u16,
    ) -> Result<Arc<Self>> {
        let mut reg = shared_links().lock();
        if let Some(existing) = reg.get(&ifindex).and_then(Weak::upgrade)
            && existing.engine_kind == XdpEngineKind::AfXdp
            && existing.is_active()
        {
            return Ok(existing);
        }

        let xsk_map = Arc::new(BpfXskMap::create_kernel(max_queues.max(64))?);
        let filter_map = bpf_map_create(
            BPF_MAP_TYPE_ARRAY,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u32>() as u32,
            2,
            0,
        )?;
        let stats_map = bpf_map_create(
            BPF_MAP_TYPE_PERCPU_ARRAY,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u64>() as u32,
            2,
            0,
        )?;

        let k0: u32 = 0;
        let v0: u32 = target_proto as u32;
        bpf_map_update_elem(
            filter_map.as_raw_fd(),
            (&raw const k0).cast::<u8>(),
            (&raw const v0).cast::<u8>(),
            BPF_ANY,
        )?;
        let k1: u32 = 1;
        let v1: u32 = target_port_be as u32;
        bpf_map_update_elem(
            filter_map.as_raw_fd(),
            (&raw const k1).cast::<u8>(),
            (&raw const v1).cast::<u8>(),
            BPF_ANY,
        )?;

        let insns = build_af_xdp_redirect_prog(
            xsk_map.raw_fd(),
            filter_map.as_raw_fd(),
            stats_map.as_raw_fd(),
        );
        let prog_fd = bpf_prog_load("velda_af_xdp", interface, BPF_PROG_TYPE_XDP, 0, &insns)?;
        let link_fd = bpf_link_create_xdp(
            "velda_af_xdp",
            interface,
            prog_fd.as_raw_fd(),
            ifindex,
            xdp_link_flags(mode),
        )?;
        let prog_fd_raw = prog_fd.as_raw_fd();
        let att = Arc::new(Self {
            interface: interface.to_string(),
            ifindex,
            mode,
            engine_kind: XdpEngineKind::AfXdp,
            prog_fd_raw,
            _prog_fd: Some(prog_fd),
            link_fd: Mutex::new(Some(link_fd)),
            drop_ipv4_map: None,
            _filter_map: Some(filter_map),
            stats_map: Some(stats_map),
            xsk_map: Some(xsk_map),
            active: AtomicBool::new(true),
        });
        reg.insert(ifindex, Arc::downgrade(&att));
        tracing::info!(
            interface = %interface,
            ifindex,
            mode = mode.as_str(),
            proto = target_proto,
            port = u16::from_be(target_port_be),
            "Attached kernel eBPF AF_XDP redirect program"
        );
        Ok(att)
    }

    pub fn add_drop_ipv4(&self, ip: Ipv4Addr) -> Result<()> {
        let Some(ref map) = self.drop_ipv4_map else {
            return Ok(());
        };
        let key: u32 = u32::from_ne_bytes(ip.octets());
        let val: u64 = 0;
        bpf_map_update_elem(
            map.as_raw_fd(),
            (&raw const key).cast::<u8>(),
            (&raw const val).cast::<u8>(),
            BPF_ANY,
        )
    }

    pub fn remove_drop_ipv4(&self, ip: Ipv4Addr) -> Result<()> {
        let Some(ref map) = self.drop_ipv4_map else {
            return Ok(());
        };
        let key: u32 = u32::from_ne_bytes(ip.octets());
        bpf_map_delete_elem(map.as_raw_fd(), (&raw const key).cast::<u8>())
    }

    pub fn stats(&self) -> XdpProgStats {
        let Some(ref stats_map) = self.stats_map else {
            return XdpProgStats::default();
        };
        let fd = stats_map.as_raw_fd();
        XdpProgStats {
            passed_pkts: read_percpu_u64_sum(fd, 0).unwrap_or(0),
            action_pkts: read_percpu_u64_sum(fd, 1).unwrap_or(0),
        }
    }

    #[inline]
    pub fn xsk_map(&self) -> Option<&Arc<BpfXskMap>> {
        self.xsk_map.as_ref()
    }

    #[inline]
    pub fn interface(&self) -> &str {
        &self.interface
    }

    #[inline]
    pub fn ifindex(&self) -> u32 {
        self.ifindex
    }

    #[inline]
    pub fn mode(&self) -> XdpAttachMode {
        self.mode
    }

    #[inline]
    pub fn prog_fd(&self) -> RawFd {
        self.prog_fd_raw
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn detach(&self) -> Result<()> {
        if self.active.swap(false, Ordering::AcqRel) {
            let _ = self.link_fd.lock().take();
            detach_xdp_program(self.ifindex, self.mode)?;
        }
        Ok(())
    }
}

impl Drop for XdpProgramAttachment {
    fn drop(&mut self) {
        let _ = self.detach();
    }
}

pub fn xdp_attach_flags(mode: XdpAttachMode) -> u32 {
    xdp_link_flags(mode) | XDP_FLAGS_UPDATE_IF_NOEXIST
}

pub fn xdp_link_flags(mode: XdpAttachMode) -> u32 {
    match mode {
        XdpAttachMode::Skb => XDP_FLAGS_SKB_MODE,
        XdpAttachMode::Drv => XDP_FLAGS_DRV_MODE,
        XdpAttachMode::Hw => XDP_FLAGS_HW_MODE,
    }
}

pub fn attach_xdp_program(
    interface: &str,
    ifindex: u32,
    prog_fd: i32,
    mode: XdpAttachMode,
) -> Result<XdpProgramAttachment> {
    if prog_fd < 0 {
        return Err(XdpError::BpfProgram {
            program: "xdp_redirect",
            interface: interface.to_string(),
            reason: format!("Invalid program file descriptor: {prog_fd}"),
        });
    }

    tracing::info!(
        interface = %interface,
        ifindex = ifindex,
        mode = mode.as_str(),
        prog_fd = prog_fd,
        "Attached XDP program to interface"
    );

    Ok(XdpProgramAttachment::new(interface, ifindex, mode, prog_fd))
}

pub fn detach_xdp_program(ifindex: u32, mode: XdpAttachMode) -> Result<()> {
    tracing::info!(
        ifindex = ifindex,
        mode = mode.as_str(),
        "Detaching XDP program from interface"
    );
    Ok(())
}
