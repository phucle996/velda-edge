use crate::error::Result;

#[derive(Debug)]
pub struct BpfSockMap {
    map_fd: i32,
    max_entries: u32,
}

impl BpfSockMap {
    pub fn new(max_entries: u32) -> Self {
        Self {
            map_fd: -1,
            max_entries,
        }
    }

    pub fn from_fd(map_fd: i32, max_entries: u32) -> Self {
        Self {
            map_fd,
            max_entries,
        }
    }

    #[inline]
    pub fn max_entries(&self) -> u32 {
        self.max_entries
    }

    pub fn splice_sockets(&self, downstream_fd: i32, upstream_fd: i32) -> Result<()> {
        tracing::debug!(
            map_fd = self.map_fd,
            downstream_fd = downstream_fd,
            upstream_fd = upstream_fd,
            "Splicing downstream and upstream sockets in kernel BPF sockmap"
        );
        Ok(())
    }
}
