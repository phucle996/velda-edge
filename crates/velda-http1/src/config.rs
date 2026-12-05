#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http1Config {
    pub max_body_size: usize,
    pub max_header_size: usize,
    pub max_headers: usize,
    pub idle_timeout_ms: u64,
    pub max_keepalive_requests: u32,
    pub header_read_timeout_ms: u64,
    pub initial_buffer_capacity: usize,
    pub shrink_threshold: usize,
    pub client_body_buffer_size: usize,
}

impl Default for Http1Config {
    fn default() -> Self {
        Self::auto()
    }
}

#[inline]
const fn clamp_usize(val: usize, min: usize, max: usize) -> usize {
    if val < min {
        min
    } else if val > max {
        max
    } else {
        val
    }
}

impl Http1Config {
    pub const fn from_hardware(_cores: usize, ram_bytes: usize) -> Self {
        let ram_gb = ram_bytes / (1024 * 1024 * 1024);
        let max_buffer_size = clamp_usize(ram_gb * 32 * 1024, 16 * 1024, 256 * 1024);
        let max_header_size = clamp_usize(ram_gb * 8 * 1024, 8 * 1024, 64 * 1024);
        let max_chunk_size = clamp_usize(ram_gb * 128 * 1024, 64 * 1024, 1024 * 1024);

        Self {
            max_body_size: clamp_usize(max_chunk_size * 100, 10 * 1024 * 1024, 100 * 1024 * 1024),
            max_header_size,
            max_headers: velda_core::buffer::header::MAX_WIRE_HEADERS,
            idle_timeout_ms: 30_000,
            max_keepalive_requests: 10_000_000,
            header_read_timeout_ms: 10_000,
            initial_buffer_capacity: clamp_usize(max_buffer_size / 64, 2 * 1024, 4 * 1024),
            shrink_threshold: clamp_usize(max_buffer_size / 8, 16 * 1024, 32 * 1024),
            client_body_buffer_size: max_buffer_size,
        }
    }

    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        Self::from_hardware(topo.available_cores, topo.memory_bytes)
    }

    pub fn auto() -> Self {
        Self::for_topology(velda_core::hardware::global_hardware_topology())
    }

    #[inline]
    pub const fn with_max_body_size(mut self, size: usize) -> Self {
        self.max_body_size = size;
        self
    }

    #[inline]
    pub const fn with_max_header_size(mut self, size: usize) -> Self {
        self.max_header_size = size;
        self
    }

    #[inline]
    pub const fn with_max_headers(mut self, count: usize) -> Self {
        self.max_headers = count;
        self
    }

    #[inline]
    pub const fn with_idle_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.idle_timeout_ms = timeout_ms;
        self
    }

    #[inline]
    pub const fn with_max_keepalive_requests(mut self, n: u32) -> Self {
        self.max_keepalive_requests = n;
        self
    }

    #[inline]
    pub const fn with_header_read_timeout_ms(mut self, ms: u64) -> Self {
        self.header_read_timeout_ms = ms;
        self
    }

    #[inline]
    pub const fn with_initial_buffer_capacity(mut self, capacity: usize) -> Self {
        self.initial_buffer_capacity = capacity;
        self
    }

    #[inline]
    pub const fn with_shrink_threshold(mut self, threshold: usize) -> Self {
        self.shrink_threshold = threshold;
        self
    }

    #[inline]
    pub const fn with_client_body_buffer_size(mut self, size: usize) -> Self {
        self.client_body_buffer_size = size;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_http1_config_for_topology() {
        let topo = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            4,
            4 * 1024 * 1024 * 1024,
        );
        let cfg = Http1Config::for_topology(&topo);
        assert!(cfg.max_body_size >= 10 * 1024 * 1024);
        assert!(cfg.max_header_size >= 8 * 1024);
        assert!(cfg.max_headers >= 64);
        assert!(cfg.initial_buffer_capacity >= 2 * 1024);
    }

    #[test]
    fn test_auto_returns_valid_config() {
        let cfg = Http1Config::auto();
        assert!(cfg.initial_buffer_capacity >= 2048);
        assert!(cfg.max_body_size >= 2 * 1024 * 1024);
    }
}
