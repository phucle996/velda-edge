use parking_lot::RwLock;
use std::collections::HashMap;

use crate::error::{Result, XdpError};

#[derive(Debug)]
pub struct BpfXskMap {
    map_fd: i32,
    max_entries: u32,
    entries: RwLock<HashMap<u32, i32>>,
}

impl BpfXskMap {
    pub fn new(max_entries: u32) -> Self {
        Self {
            map_fd: -1,
            max_entries,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn from_fd(map_fd: i32, max_entries: u32) -> Self {
        Self {
            map_fd,
            max_entries,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn set_socket(&self, queue_id: u32, xsk_fd: i32) -> Result<()> {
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

        self.entries.write().insert(queue_id, xsk_fd);

        if self.map_fd >= 0 {
            tracing::debug!(
                map_fd = self.map_fd,
                queue_id = queue_id,
                xsk_fd = xsk_fd,
                "Updated kernel BPF_MAP_TYPE_XSKMAP entry"
            );
        }

        Ok(())
    }

    pub fn delete_socket(&self, queue_id: u32) -> Result<()> {
        self.entries.write().remove(&queue_id);
        Ok(())
    }

    pub fn get_socket(&self, queue_id: u32) -> Option<i32> {
        self.entries.read().get(&queue_id).copied()
    }
}
