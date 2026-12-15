use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use crate::error::{Result, XdpError};
use crate::ffi::{
    BPF_LINK_CREATE, BPF_MAP_CREATE, BPF_MAP_DELETE_ELEM, BPF_MAP_LOOKUP_ELEM, BPF_MAP_UPDATE_ELEM,
    BPF_PROG_ATTACH, BPF_PROG_DETACH, BPF_PROG_LOAD, BPF_XDP, SO_COOKIE, bpf_attr_link_create,
    bpf_attr_map_create, bpf_attr_map_elem, bpf_attr_prog_attach, bpf_attr_prog_load, bpf_insn,
};

#[inline]
fn bpf_syscall(cmd: u32, attr: *const libc::c_void, size: usize) -> std::io::Result<i64> {
    // SAFETY: Caller passes a valid zero-padded bpf_attr struct of `size` bytes matching `cmd`.
    let ret = unsafe { libc::syscall(libc::SYS_bpf, cmd as libc::c_long, attr, size) };
    if ret < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(ret as i64)
    }
}

pub fn bpf_map_create(
    map_type: u32,
    key_size: u32,
    value_size: u32,
    max_entries: u32,
    map_flags: u32,
) -> Result<OwnedFd> {
    let attr = bpf_attr_map_create {
        map_type,
        key_size,
        value_size,
        max_entries,
        map_flags,
        _pad: [0; 148],
    };
    let fd = bpf_syscall(
        BPF_MAP_CREATE,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_map_create>(),
    )
    .map_err(|e| map_bpf_io_err("bpf_map_create", e))?;
    // SAFETY: Kernel returned a fresh valid file descriptor on success.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

pub fn bpf_map_update_elem(
    map_fd: RawFd,
    key: *const u8,
    value: *const u8,
    flags: u64,
) -> Result<()> {
    let attr = bpf_attr_map_elem {
        map_fd: map_fd as u32,
        _pad0: 0,
        key: key as u64,
        value: value as u64,
        flags,
        _pad1: [0; 136],
    };
    bpf_syscall(
        BPF_MAP_UPDATE_ELEM,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_map_elem>(),
    )
    .map_err(|e| map_bpf_io_err("bpf_map_update_elem", e))?;
    Ok(())
}

pub fn bpf_map_delete_elem(map_fd: RawFd, key: *const u8) -> Result<()> {
    let attr = bpf_attr_map_elem {
        map_fd: map_fd as u32,
        _pad0: 0,
        key: key as u64,
        value: 0,
        flags: 0,
        _pad1: [0; 136],
    };
    match bpf_syscall(
        BPF_MAP_DELETE_ELEM,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_map_elem>(),
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(()),
        Err(e) => Err(map_bpf_io_err("bpf_map_delete_elem", e)),
    }
}

pub fn bpf_map_lookup_elem(map_fd: RawFd, key: *const u8, value: *mut u8) -> Result<bool> {
    let attr = bpf_attr_map_elem {
        map_fd: map_fd as u32,
        _pad0: 0,
        key: key as u64,
        value: value as u64,
        flags: 0,
        _pad1: [0; 136],
    };
    match bpf_syscall(
        BPF_MAP_LOOKUP_ELEM,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_map_elem>(),
    ) {
        Ok(_) => Ok(true),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(false),
        Err(e) => Err(map_bpf_io_err("bpf_map_lookup_elem", e)),
    }
}

pub fn read_percpu_u64_sum(map_fd: RawFd, key: u32) -> Result<u64> {
    let ncpus = possible_cpu_count().max(1);
    let mut vals = vec![0u64; ncpus];
    if !bpf_map_lookup_elem(
        map_fd,
        (&raw const key).cast::<u8>(),
        vals.as_mut_ptr().cast::<u8>(),
    )? {
        return Ok(0);
    }
    Ok(vals.into_iter().fold(0u64, u64::wrapping_add))
}

fn possible_cpu_count() -> usize {
    if let Ok(raw) = std::fs::read_to_string("/sys/devices/system/cpu/possible") {
        let trimmed = raw.trim();
        let mut max_id = 0usize;
        for part in trimmed.split(',') {
            if let Some((_, hi)) = part.split_once('-') {
                if let Ok(v) = hi.parse::<usize>() {
                    max_id = max_id.max(v);
                }
            } else if let Ok(v) = part.parse::<usize>() {
                max_id = max_id.max(v);
            }
        }
        return max_id + 1;
    }
    // SAFETY: sysconf(_SC_NPROCESSORS_CONF) has no preconditions.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) };
    if n > 0 { n as usize } else { 1 }
}

pub fn bpf_prog_load(
    program_name: &'static str,
    interface: &str,
    prog_type: u32,
    expected_attach_type: u32,
    insns: &[bpf_insn],
) -> Result<OwnedFd> {
    let license = b"GPL\0";
    let mut name_buf = [0u8; 16];
    let copy_len = program_name.len().min(15);
    name_buf[..copy_len].copy_from_slice(&program_name.as_bytes()[..copy_len]);

    let mut attr = bpf_attr_prog_load {
        prog_type,
        insn_cnt: insns.len() as u32,
        insns: insns.as_ptr() as u64,
        license: license.as_ptr() as u64,
        log_level: 0,
        log_size: 0,
        log_buf: 0,
        kern_version: 0,
        prog_flags: 0,
        prog_name: name_buf,
        prog_ifindex: 0,
        expected_attach_type,
        _pad: [0; 96],
    };

    match bpf_syscall(
        BPF_PROG_LOAD,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_prog_load>(),
    ) {
        Ok(fd) => {
            // SAFETY: Kernel returned a valid BPF program fd.
            Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
        }
        Err(err) => {
            if err.raw_os_error() == Some(libc::EPERM) {
                return Err(XdpError::PermissionDenied {
                    operation: program_name,
                    required_caps: "CAP_BPF + CAP_NET_ADMIN",
                    reason: "Kernel rejected BPF_PROG_LOAD due to missing privileges",
                });
            }
            let mut log = vec![0u8; 16 * 1024];
            attr.log_level = 1;
            attr.log_size = log.len() as u32;
            attr.log_buf = log.as_mut_ptr() as u64;
            let _ = bpf_syscall(
                BPF_PROG_LOAD,
                (&raw const attr).cast(),
                std::mem::size_of::<bpf_attr_prog_load>(),
            );
            let nul = log.iter().position(|&b| b == 0).unwrap_or(log.len());
            let verifier_msg = String::from_utf8_lossy(&log[..nul]).trim().to_string();
            let reason = if verifier_msg.is_empty() {
                format!("{err}")
            } else {
                format!("{err}; verifier: {verifier_msg}")
            };
            Err(XdpError::BpfProgram {
                program: program_name,
                interface: interface.to_string(),
                reason,
            })
        }
    }
}

pub fn bpf_link_create_xdp(
    program_name: &'static str,
    interface: &str,
    prog_fd: RawFd,
    ifindex: u32,
    flags: u32,
) -> Result<OwnedFd> {
    let attr = bpf_attr_link_create {
        prog_fd: prog_fd as u32,
        target_ifindex: ifindex,
        attach_type: BPF_XDP,
        flags,
        _pad: [0; 152],
    };
    let fd = bpf_syscall(
        BPF_LINK_CREATE,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_link_create>(),
    )
    .map_err(|e| {
        if e.raw_os_error() == Some(libc::EPERM) {
            XdpError::PermissionDenied {
                operation: "bpf_link_create(BPF_XDP)",
                required_caps: "CAP_BPF + CAP_NET_ADMIN",
                reason: "Kernel rejected XDP interface attachment",
            }
        } else {
            XdpError::BpfProgram {
                program: program_name,
                interface: interface.to_string(),
                reason: format!("BPF_LINK_CREATE(BPF_XDP) failed: {e}"),
            }
        }
    })?;
    // SAFETY: Kernel returned a valid BPF link fd; closing it atomically detaches XDP.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

pub fn bpf_prog_attach(
    target_fd: RawFd,
    prog_fd: RawFd,
    attach_type: u32,
    flags: u32,
) -> Result<()> {
    let attr = bpf_attr_prog_attach {
        target_fd: target_fd as u32,
        attach_bpf_fd: prog_fd as u32,
        attach_type,
        attach_flags: flags,
        _pad: [0; 152],
    };
    bpf_syscall(
        BPF_PROG_ATTACH,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_prog_attach>(),
    )
    .map_err(|e| map_bpf_io_err("bpf_prog_attach", e))?;
    Ok(())
}

pub fn bpf_prog_detach(target_fd: RawFd, prog_fd: RawFd, attach_type: u32) -> Result<()> {
    let attr = bpf_attr_prog_attach {
        target_fd: target_fd as u32,
        attach_bpf_fd: prog_fd as u32,
        attach_type,
        attach_flags: 0,
        _pad: [0; 152],
    };
    let _ = bpf_syscall(
        BPF_PROG_DETACH,
        (&raw const attr).cast(),
        std::mem::size_of::<bpf_attr_prog_attach>(),
    );
    Ok(())
}

pub fn socket_cookie(fd: RawFd) -> Result<u64> {
    let mut cookie: u64 = 0;
    let mut len: libc::socklen_t = std::mem::size_of::<u64>() as libc::socklen_t;
    // SAFETY: `cookie` is a valid aligned u64 buffer with `len == 8`.
    let ret = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_COOKIE,
            (&raw mut cookie).cast(),
            &raw mut len,
        )
    };
    if ret < 0 {
        let err = std::io::Error::last_os_error();
        return Err(XdpError::SocketOption {
            option: "SO_COOKIE",
            errno: err.raw_os_error().unwrap_or(0),
            details: err.to_string(),
        });
    }
    Ok(cookie)
}

fn map_bpf_io_err(op: &'static str, err: std::io::Error) -> XdpError {
    if err.raw_os_error() == Some(libc::EPERM) {
        XdpError::PermissionDenied {
            operation: op,
            required_caps: "CAP_BPF + CAP_NET_ADMIN",
            reason: "Kernel rejected BPF syscall due to missing privileges",
        }
    } else {
        XdpError::Io(err)
    }
}
