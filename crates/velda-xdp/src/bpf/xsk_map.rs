use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

use parking_lot::RwLock;

use crate::bpf::sys::{bpf_map_create, bpf_map_delete_elem, bpf_map_update_elem};
use crate::error::{Result, XdpError};
use crate::ffi::{BPF_ANY, BPF_MAP_TYPE_XSKMAP};

#[derive(Debug)]
pub struct BpfXskMap {
    _map_fd: Option<OwnedFd>,
    raw_fd: RawFd,
    max_entries: u32,
    entries: RwLock<HashMap<u32, RawFd>>,
}

impl BpfXskMap {
    pub fn new(max_entries: u32) -> Self {
        Self {
            _map_fd: None,
            raw_fd: -1,
            max_entries,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn create_kernel(max_entries: u32) -> Result<Self> {
        let fd = bpf_map_create(
            BPF_MAP_TYPE_XSKMAP,
            std::mem::size_of::<u32>() as u32,
            std::mem::size_of::<u32>() as u32,
            max_entries.max(1),
            0,
        )?;
        let raw_fd = fd.as_raw_fd();
        Ok(Self {
            _map_fd: Some(fd),
            raw_fd,
            max_entries: max_entries.max(1),
            entries: RwLock::new(HashMap::new()),
        })
    }

    pub fn from_fd(map_fd: i32, max_entries: u32) -> Self {
        Self {
            _map_fd: None,
            raw_fd: map_fd,
            max_entries,
            entries: RwLock::new(HashMap::new()),
        }
    }

    #[inline]
    pub fn raw_fd(&self) -> RawFd {
        self.raw_fd
    }

    pub fn set_socket(&self, queue_id: u32, xsk_fd: RawFd) -> Result<()> {
        if queue_id >= self.max_entries {
            return Err(XdpError::BpfProgram {
                program: "xsk_map",
                interface: "local".to_string(),
                reason: format!(
                    "Queue ID {queue_id} exceeds map capacity {}",
                    self.max_entries
                ),
            });
        }

        if self.raw_fd >= 0 {
            let fd_u32 = xsk_fd as u32;
            bpf_map_update_elem(
                self.raw_fd,
                (&raw const queue_id).cast::<u8>(),
                (&raw const fd_u32).cast::<u8>(),
                BPF_ANY,
            )?;
        }

        self.entries.write().insert(queue_id, xsk_fd);
        Ok(())
    }

    pub fn delete_socket(&self, queue_id: u32) -> Result<()> {
        if self.raw_fd >= 0 {
            bpf_map_delete_elem(self.raw_fd, (&raw const queue_id).cast::<u8>())?;
        }
        self.entries.write().remove(&queue_id);
        Ok(())
    }

    pub fn get_socket(&self, queue_id: u32) -> Option<RawFd> {
        self.entries.read().get(&queue_id).copied()
    }
}
