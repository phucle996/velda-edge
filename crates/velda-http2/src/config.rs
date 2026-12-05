#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http2Config {
    pub max_body_size: usize,
    pub max_header_size: usize,
    pub idle_timeout_ms: u64,
    pub max_concurrent_streams: u32,
    pub initial_connection_window_size: u32,
    pub initial_stream_window_size: u32,
    pub max_frame_size: u32,
    pub max_header_list_size: u32,
    pub enable_push: bool,
    pub max_send_buffer_size: usize,
    pub max_consecutive_resets: u32,
    pub max_pending_control_frames: u32,
    pub max_continuation_frames: u32,
    pub max_requests_per_connection: u32,
    pub max_connection_duration_secs: u32,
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

#[inline]
const fn max_usize(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

impl Http2Config {
    pub fn auto() -> Self {
        let hw = velda_core::hardware::global_hardware_topology();
        Self::from_hardware(hw.available_cores, hw.memory.total_bytes)
    }

    pub const fn from_hardware(cores: usize, ram_bytes: usize) -> Self {
        const KB: usize = 1024;
        const MB: usize = 1024 * KB;

        let cores = max_usize(cores, 1);

        let max_concurrent_streams = clamp_usize(cores * 64, 128, 1024) as u32;

        let stream_win_bytes = clamp_usize(ram_bytes / 8192, 256 * KB, 4 * MB);
        let initial_stream_window_size = stream_win_bytes as u32;

        let conn_win_mult = clamp_usize(cores * 2, 4, 16);
        let initial_connection_window_size =
            clamp_usize(stream_win_bytes * conn_win_mult, 2 * MB, 64 * MB) as u32;

        let max_send_buffer_size = stream_win_bytes;

        let max_body_size = clamp_usize(ram_bytes / 256, 8 * MB, 64 * MB);

        let max_header_size = clamp_usize(ram_bytes / 131_072, 16 * KB, 64 * KB);

        let idle_timeout_ms = 30_000;
        let max_frame_size = clamp_usize(ram_bytes / 131_072, 64 * KB, 256 * KB) as u32;
        let max_header_list_size = max_header_size as u32;

        let max_consecutive_resets = clamp_usize(cores * 200, 200, 2000) as u32;
        let max_pending_control_frames = clamp_usize(cores * 100, 100, 1000) as u32;
        let max_continuation_frames = clamp_usize(cores * 4, 8, 32) as u32;

        Self {
            max_body_size,
            max_header_size,
            idle_timeout_ms,
            max_concurrent_streams,
            initial_connection_window_size,
            initial_stream_window_size,
            max_frame_size,
            max_header_list_size,
            enable_push: false,
            max_send_buffer_size,
            max_consecutive_resets,
            max_pending_control_frames,
            max_continuation_frames,
            max_requests_per_connection: 10_000_000,
            max_connection_duration_secs: 7200,
        }
    }

    pub fn for_topology(topo: &velda_core::hardware::HardwareTopology) -> Self {
        Self::from_hardware(topo.available_cores, topo.memory_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_returns_valid_config() {
        let config = Http2Config::auto();
        assert!(config.max_concurrent_streams >= 64);
        assert!(config.max_header_size >= 16 * 1024);
        assert!(config.max_frame_size >= 16 * 1024);
    }

    #[test]
    fn test_from_hardware_continuous_scaling() {
        let edge_2c_4g = Http2Config::from_hardware(2, 4 * 1024 * 1024 * 1024);
        assert_eq!(edge_2c_4g.max_concurrent_streams, 128);
        assert_eq!(edge_2c_4g.initial_stream_window_size, 512 * 1024);
        assert_eq!(edge_2c_4g.initial_connection_window_size, 2 * 1024 * 1024);
        assert_eq!(edge_2c_4g.max_send_buffer_size, 512 * 1024);
        assert_eq!(edge_2c_4g.max_frame_size, 64 * 1024);

        let vm_4c_16g = Http2Config::from_hardware(4, 16 * 1024 * 1024 * 1024);
        assert_eq!(vm_4c_16g.max_concurrent_streams, 256);
        assert_eq!(vm_4c_16g.initial_stream_window_size, 2 * 1024 * 1024);
        assert_eq!(vm_4c_16g.initial_connection_window_size, 16 * 1024 * 1024);
        assert_eq!(vm_4c_16g.max_send_buffer_size, 2 * 1024 * 1024);
        assert_eq!(vm_4c_16g.max_frame_size, 128 * 1024);

        let server_64c_128g = Http2Config::from_hardware(64, 128 * 1024 * 1024 * 1024);
        assert_eq!(server_64c_128g.max_concurrent_streams, 1024);
        assert_eq!(server_64c_128g.initial_stream_window_size, 4 * 1024 * 1024);
        assert_eq!(
            server_64c_128g.initial_connection_window_size,
            64 * 1024 * 1024
        );
        assert_eq!(server_64c_128g.max_send_buffer_size, 4 * 1024 * 1024);
        assert_eq!(server_64c_128g.max_frame_size, 256 * 1024);
    }

    #[test]
    fn test_for_topology() {
        let topo = velda_core::hardware::HardwareTopology::with_workers_and_memory(
            4,
            8 * 1024 * 1024 * 1024,
        );
        let config = Http2Config::for_topology(&topo);
        assert_eq!(config.max_concurrent_streams, 256);
        assert_eq!(config.initial_stream_window_size, 1024 * 1024);
        assert_eq!(config.initial_connection_window_size, 8 * 1024 * 1024);
        assert_eq!(config.max_send_buffer_size, 1024 * 1024);
        assert_eq!(config.max_body_size, 32 * 1024 * 1024);
        assert_eq!(config.max_frame_size, 64 * 1024);
    }
}
