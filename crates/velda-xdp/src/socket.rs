use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;

use crate::config::{XdpAttachMode, XdpConfig, XdpZeroCopyMode};
use crate::error::{Result, XdpError};
use crate::ffi::{
    AF_XDP, SOL_XDP, XDP_COPY, XDP_MMAP_OFFSETS, XDP_PGOFF_RX_RING, XDP_PGOFF_TX_RING, XDP_RX_RING,
    XDP_TX_RING, XDP_UMEM_COMPLETION_RING, XDP_UMEM_FILL_RING, XDP_UMEM_PGOFF_COMPLETION_RING,
    XDP_UMEM_PGOFF_FILL_RING, XDP_UMEM_REG, XDP_USE_NEED_WAKEUP, XDP_ZEROCOPY, sockaddr_xdp,
    xdp_desc, xdp_mmap_offsets, xdp_umem_reg,
};
use crate::pool::XdpSlabArena;
use crate::rings::{CompletionRing, FillRing, RxRing, TxRing};
use crate::stack::frame::{ETH_IPV4_UDP_HEADER_LEN, UdpIpv4FrameHeader, encode_eth_ipv4_udp_frame};

struct RingMapping {
    ptr: *mut libc::c_void,
    len: usize,
}

// SAFETY: The mmap region is owned exclusively by this socket and unmapped on Drop.
unsafe impl Send for RingMapping {}
// SAFETY: Shared only via immutable `XdpSocketShared`; mutable ring access is partitioned across `XdpRxHalf` and `XdpTxHalf`.
unsafe impl Sync for RingMapping {}

impl Drop for RingMapping {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.ptr != libc::MAP_FAILED && self.len > 0 {
            // SAFETY: `self.ptr` and `self.len` come directly from a successful `libc::mmap`.
            unsafe {
                libc::munmap(self.ptr, self.len);
            }
        }
    }
}

struct XdpSocketShared {
    // QUIRK: Field order is load-bearing for Drop: unmap rings -> close AF_XDP fd -> release UMEM arena.
    _fill_map: RingMapping,
    _comp_map: RingMapping,
    _rx_map: RingMapping,
    _tx_map: RingMapping,
    fd: OwnedFd,
    arena: XdpSlabArena,
    queue_id: u32,
    zero_copy: bool,
    need_wakeup: bool,
}

pub struct XdpSocket {
    fill: FillRing,
    comp: CompletionRing,
    rx: RxRing,
    tx: TxRing,
    tx_free: Vec<u64>,
    rx_recycle: Vec<u64>,
    shared: Arc<XdpSocketShared>,
}

pub struct XdpRxHalf {
    fill: FillRing,
    rx: RxRing,
    rx_recycle: Vec<u64>,
    shared: Arc<XdpSocketShared>,
}

pub struct XdpTxHalf {
    comp: CompletionRing,
    tx: TxRing,
    tx_free: Vec<u64>,
    ip_id: u16,
    tx_pkts: u64,
    shared: Arc<XdpSocketShared>,
}

impl std::fmt::Debug for XdpSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XdpSocket")
            .field("fd", &self.shared.fd.as_raw_fd())
            .field("queue_id", &self.shared.queue_id)
            .field("zero_copy", &self.shared.zero_copy)
            .finish()
    }
}

impl std::fmt::Debug for XdpRxHalf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XdpRxHalf")
            .field("fd", &self.shared.fd.as_raw_fd())
            .field("queue_id", &self.shared.queue_id)
            .field("zero_copy", &self.shared.zero_copy)
            .finish()
    }
}

impl std::fmt::Debug for XdpTxHalf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XdpTxHalf")
            .field("fd", &self.shared.fd.as_raw_fd())
            .field("queue_id", &self.shared.queue_id)
            .field("zero_copy", &self.shared.zero_copy)
            .finish()
    }
}

fn setsockopt_val<T>(fd: RawFd, opt: i32, name: &'static str, val: &T) -> Result<()> {
    // SAFETY: `val` is a valid aligned `T` for the duration of `setsockopt`.
    let ret = unsafe {
        libc::setsockopt(
            fd,
            SOL_XDP,
            opt,
            (val as *const T).cast(),
            std::mem::size_of::<T>() as libc::socklen_t,
        )
    };
    if ret < 0 {
        let err = std::io::Error::last_os_error();
        return Err(XdpError::SocketOption {
            option: name,
            errno: err.raw_os_error().unwrap_or(0),
            details: err.to_string(),
        });
    }
    Ok(())
}

fn mmap_ring(fd: RawFd, len: usize, pgoff: u64, name: &'static str) -> Result<RingMapping> {
    // SAFETY: `fd` is an active AF_XDP socket with ring sizes registered via setsockopt.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_POPULATE,
            fd,
            pgoff as libc::off_t,
        )
    };
    if ptr == libc::MAP_FAILED || ptr.is_null() {
        let err = std::io::Error::last_os_error();
        return Err(XdpError::SocketOption {
            option: name,
            errno: err.raw_os_error().unwrap_or(0),
            details: err.to_string(),
        });
    }
    Ok(RingMapping { ptr, len })
}

impl XdpSocket {
    pub fn open(ifindex: u32, config: &XdpConfig, arena: XdpSlabArena) -> Result<Self> {
        // SAFETY: Standard Linux AF_XDP socket creation.
        let raw_fd = unsafe {
            libc::socket(
                AF_XDP,
                libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if raw_fd < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EPERM) {
                return Err(XdpError::PermissionDenied {
                    operation: "socket(AF_XDP)",
                    required_caps: "CAP_NET_RAW + CAP_NET_ADMIN",
                    reason: "AF_XDP socket creation requires root or CAP_NET_RAW",
                });
            }
            return Err(XdpError::Io(err));
        }
        // SAFETY: Kernel returned a fresh valid AF_XDP file descriptor.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

        let umem_reg = xdp_umem_reg {
            addr: arena.base_ptr() as u64,
            len: arena.total_bytes() as u64,
            chunk_size: arena.frame_size() as u32,
            headroom: 0,
            flags: 0,
            tx_metadata_len: 0,
        };
        setsockopt_val(fd.as_raw_fd(), XDP_UMEM_REG, "XDP_UMEM_REG", &umem_reg)?;
        setsockopt_val(
            fd.as_raw_fd(),
            XDP_UMEM_FILL_RING,
            "XDP_UMEM_FILL_RING",
            &config.fill_ring_size,
        )?;
        setsockopt_val(
            fd.as_raw_fd(),
            XDP_UMEM_COMPLETION_RING,
            "XDP_UMEM_COMPLETION_RING",
            &config.comp_ring_size,
        )?;
        setsockopt_val(
            fd.as_raw_fd(),
            XDP_RX_RING,
            "XDP_RX_RING",
            &config.rx_ring_size,
        )?;
        setsockopt_val(
            fd.as_raw_fd(),
            XDP_TX_RING,
            "XDP_TX_RING",
            &config.tx_ring_size,
        )?;

        let mut offsets = xdp_mmap_offsets::default();
        let mut optlen = std::mem::size_of::<xdp_mmap_offsets>() as libc::socklen_t;
        // SAFETY: `offsets` is a valid aligned struct matching kernel `xdp_mmap_offsets`.
        let ret = unsafe {
            libc::getsockopt(
                fd.as_raw_fd(),
                SOL_XDP,
                XDP_MMAP_OFFSETS,
                (&raw mut offsets).cast(),
                &raw mut optlen,
            )
        };
        if ret < 0 {
            let err = std::io::Error::last_os_error();
            return Err(XdpError::SocketOption {
                option: "XDP_MMAP_OFFSETS",
                errno: err.raw_os_error().unwrap_or(0),
                details: err.to_string(),
            });
        }

        let fill_len = offsets.fr.desc as usize
            + (config.fill_ring_size as usize) * std::mem::size_of::<u64>();
        let comp_len = offsets.cr.desc as usize
            + (config.comp_ring_size as usize) * std::mem::size_of::<u64>();
        let rx_len = offsets.rx.desc as usize
            + (config.rx_ring_size as usize) * std::mem::size_of::<xdp_desc>();
        let tx_len = offsets.tx.desc as usize
            + (config.tx_ring_size as usize) * std::mem::size_of::<xdp_desc>();

        let fill_map = mmap_ring(
            fd.as_raw_fd(),
            fill_len,
            XDP_UMEM_PGOFF_FILL_RING,
            "mmap(FILL_RING)",
        )?;
        let comp_map = mmap_ring(
            fd.as_raw_fd(),
            comp_len,
            XDP_UMEM_PGOFF_COMPLETION_RING,
            "mmap(COMPLETION_RING)",
        )?;
        let rx_map = mmap_ring(fd.as_raw_fd(), rx_len, XDP_PGOFF_RX_RING, "mmap(RX_RING)")?;
        let tx_map = mmap_ring(fd.as_raw_fd(), tx_len, XDP_PGOFF_TX_RING, "mmap(TX_RING)")?;

        let base_flags = if config.need_wakeup {
            XDP_USE_NEED_WAKEUP
        } else {
            0
        };
        let try_zc = match config.zero_copy_mode {
            XdpZeroCopyMode::Copy => false,
            XdpZeroCopyMode::ZeroCopy => true,
            XdpZeroCopyMode::Auto => config.attach_mode != XdpAttachMode::Skb,
        };
        let bind_flags = base_flags | if try_zc { XDP_ZEROCOPY } else { XDP_COPY };
        let mut sxdp = sockaddr_xdp {
            sxdp_family: AF_XDP as u16,
            sxdp_flags: bind_flags,
            sxdp_ifindex: ifindex,
            sxdp_queue_id: config.queue_id,
            sxdp_shared_umem_fd: 0,
        };

        let mut actual_zero_copy = try_zc;
        // SAFETY: `sxdp` is a valid kernel `sockaddr_xdp` structure.
        let mut bind_ret = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&raw const sxdp).cast(),
                std::mem::size_of::<sockaddr_xdp>() as libc::socklen_t,
            )
        };
        if bind_ret < 0 && config.zero_copy_mode == XdpZeroCopyMode::Auto && try_zc {
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if errno == libc::EOPNOTSUPP || errno == libc::EINVAL {
                tracing::warn!(
                    interface = %config.interface,
                    queue_id = config.queue_id,
                    errno,
                    "AF_XDP zero_copy_mode=auto: driver lacks XDP_ZEROCOPY DMA support; falling back to XDP_COPY"
                );
                sxdp.sxdp_flags = base_flags | XDP_COPY;
                actual_zero_copy = false;
                // SAFETY: Retrying AF_XDP bind in XDP_COPY mode under explicit `zero_copy_mode = auto`.
                bind_ret = unsafe {
                    libc::bind(
                        fd.as_raw_fd(),
                        (&raw const sxdp).cast(),
                        std::mem::size_of::<sockaddr_xdp>() as libc::socklen_t,
                    )
                };
            }
        }
        if bind_ret < 0 {
            let err = std::io::Error::last_os_error();
            return Err(XdpError::SocketOption {
                option: if actual_zero_copy {
                    "bind(AF_XDP, XDP_ZEROCOPY)"
                } else {
                    "bind(AF_XDP, XDP_COPY)"
                },
                errno: err.raw_os_error().unwrap_or(0),
                details: err.to_string(),
            });
        }

        // SAFETY: All 4 ring mappings cover the kernel-reported offsets and ring sizes for the lifetime of `XdpSocket`.
        let (mut fill, comp, rx, tx) = unsafe {
            let fp = fill_map.ptr.cast::<u8>();
            let cp = comp_map.ptr.cast::<u8>();
            let rp = rx_map.ptr.cast::<u8>();
            let tp = tx_map.ptr.cast::<u8>();
            (
                FillRing::from_raw(
                    fp.add(offsets.fr.producer as usize).cast::<u32>(),
                    fp.add(offsets.fr.consumer as usize).cast::<u32>(),
                    fp.add(offsets.fr.desc as usize).cast::<u64>(),
                    fp.add(offsets.fr.flags as usize).cast::<u32>(),
                    config.fill_ring_size,
                ),
                CompletionRing::from_raw(
                    cp.add(offsets.cr.producer as usize).cast::<u32>(),
                    cp.add(offsets.cr.consumer as usize).cast::<u32>(),
                    cp.add(offsets.cr.desc as usize).cast::<u64>(),
                    cp.add(offsets.cr.flags as usize).cast::<u32>(),
                    config.comp_ring_size,
                ),
                RxRing::from_raw(
                    rp.add(offsets.rx.producer as usize).cast::<u32>(),
                    rp.add(offsets.rx.consumer as usize).cast::<u32>(),
                    rp.add(offsets.rx.desc as usize).cast::<xdp_desc>(),
                    rp.add(offsets.rx.flags as usize).cast::<u32>(),
                    config.rx_ring_size,
                ),
                TxRing::from_raw(
                    tp.add(offsets.tx.producer as usize).cast::<u32>(),
                    tp.add(offsets.tx.consumer as usize).cast::<u32>(),
                    tp.add(offsets.tx.desc as usize).cast::<xdp_desc>(),
                    tp.add(offsets.tx.flags as usize).cast::<u32>(),
                    config.tx_ring_size,
                ),
            )
        };

        let frame_size = arena.frame_size() as u64;
        let total_frames = arena.frame_count() as usize;
        let rx_frames = (total_frames / 2).min(config.fill_ring_size as usize);
        let init_fill: Vec<u64> = (0..rx_frames).map(|i| (i as u64) * frame_size).collect();
        let queued = fill.enqueue_batch(&init_fill);
        let tx_free: Vec<u64> = (rx_frames..total_frames)
            .map(|i| (i as u64) * frame_size)
            .collect();

        tracing::info!(
            fd = fd.as_raw_fd(),
            ifindex,
            queue_id = config.queue_id,
            zero_copy = actual_zero_copy,
            prefilled_rx = queued,
            tx_frames = tx_free.len(),
            "Opened kernel AF_XDP socket with UMEM rings"
        );

        Ok(Self {
            fill,
            comp,
            rx,
            tx,
            tx_free,
            rx_recycle: Vec::with_capacity(64),
            shared: Arc::new(XdpSocketShared {
                _fill_map: fill_map,
                _comp_map: comp_map,
                _rx_map: rx_map,
                _tx_map: tx_map,
                fd,
                arena,
                queue_id: config.queue_id,
                zero_copy: actual_zero_copy,
                need_wakeup: config.need_wakeup,
            }),
        })
    }

    pub fn into_split(self) -> (XdpRxHalf, XdpTxHalf) {
        let rx_half = XdpRxHalf {
            fill: self.fill,
            rx: self.rx,
            rx_recycle: self.rx_recycle,
            shared: Arc::clone(&self.shared),
        };
        let tx_half = XdpTxHalf {
            comp: self.comp,
            tx: self.tx,
            tx_free: self.tx_free,
            ip_id: 1,
            tx_pkts: 0,
            shared: self.shared,
        };
        (rx_half, tx_half)
    }

    #[inline]
    pub fn raw_fd(&self) -> RawFd {
        self.shared.fd.as_raw_fd()
    }

    #[inline]
    pub fn queue_id(&self) -> u32 {
        self.shared.queue_id
    }
}

impl XdpRxHalf {
    #[inline]
    pub fn queue_id(&self) -> u32 {
        self.shared.queue_id
    }

    #[inline]
    pub fn arena(&self) -> &XdpSlabArena {
        &self.shared.arena
    }

    #[inline]
    pub fn recv_descs(&mut self, out: &mut [xdp_desc]) -> usize {
        self.rx.dequeue_batch(out)
    }

    pub fn recycle_rx_descs(&mut self, descs: &[xdp_desc]) {
        if descs.is_empty() {
            return;
        }
        let frame_mask = !((self.shared.arena.frame_size() as u64) - 1);
        self.rx_recycle.clear();
        for d in descs {
            self.rx_recycle.push(d.addr & frame_mask);
        }
        let mut offset = 0;
        while offset < self.rx_recycle.len() {
            let n = self.fill.enqueue_batch(&self.rx_recycle[offset..]);
            if n == 0 {
                break;
            }
            offset += n;
        }
        if self.shared.need_wakeup && self.fill.needs_wakeup() {
            let mut pfd = libc::pollfd {
                fd: self.shared.fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: Standard AF_XDP RX/Fill wakeup kick via zero-timeout poll.
            unsafe {
                libc::poll(&raw mut pfd, 1, 0);
            }
        }
    }
}

impl XdpTxHalf {
    #[inline]
    pub fn tx_pkts(&self) -> u64 {
        self.tx_pkts
    }

    pub fn enqueue_udp_ipv4_frame(&mut self, mut hdr: UdpIpv4FrameHeader, payload: &[u8]) -> bool {
        if self.tx_free.is_empty() {
            self.reclaim_comp();
        }
        let Some(addr) = self.tx_free.pop() else {
            return false;
        };
        let need_len = ETH_IPV4_UDP_HEADER_LEN + payload.len();
        if need_len > self.shared.arena.frame_size() {
            self.tx_free.push(addr);
            return false;
        }
        let Some(frame_ptr) = self.shared.arena.umem_frame_ptr(addr, need_len) else {
            self.tx_free.push(addr);
            return false;
        };
        // SAFETY: `addr` was exclusively popped from `self.tx_free` (disjoint from RX frames) and `frame_ptr` covers `need_len` bytes in UMEM.
        let dst = unsafe { std::slice::from_raw_parts_mut(frame_ptr, need_len) };
        hdr.ip_id = self.ip_id;
        let Some(written) = encode_eth_ipv4_udp_frame(dst, &hdr, payload) else {
            self.tx_free.push(addr);
            return false;
        };
        let desc = [xdp_desc {
            addr,
            len: written as u32,
            options: 0,
        }];
        if self.tx.enqueue_batch(&desc) == 0 {
            self.tx_free.push(addr);
            return false;
        }
        self.ip_id = self.ip_id.wrapping_add(1);
        self.tx_pkts += 1;
        true
    }

    #[inline]
    pub fn flush_tx(&mut self) {
        if !self.shared.need_wakeup || self.tx.needs_wakeup() {
            // SAFETY: Standard AF_XDP TX wakeup kick via zero-length nonblocking sendto.
            unsafe {
                libc::sendto(
                    self.shared.fd.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    libc::MSG_DONTWAIT,
                    std::ptr::null(),
                    0,
                );
            }
        }
        if self.tx_free.len() < 256 {
            self.reclaim_comp();
        }
    }

    fn reclaim_comp(&mut self) {
        let mut completed = [0u64; 64];
        loop {
            let n = self.comp.dequeue_batch(&mut completed);
            if n == 0 {
                break;
            }
            self.tx_free.extend_from_slice(&completed[..n]);
        }
    }
}

impl AsRawFd for XdpRxHalf {
    #[inline]
    fn as_raw_fd(&self) -> RawFd {
        self.shared.fd.as_raw_fd()
    }
}

impl AsFd for XdpRxHalf {
    #[inline]
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.shared.fd.as_fd()
    }
}
