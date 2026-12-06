#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http3Config {
    pub max_body_size: usize,
    pub max_header_size: usize,
    pub idle_timeout_ms: u64,
    pub max_concurrent_streams: u32,
    pub max_concurrent_uni_streams: u32,
    pub max_qpack_table_capacity: usize,
    pub max_pending_handshakes: u32,
    pub stream_receive_window: u32,
    pub conn_receive_window: u64,
    pub conn_send_window: u64,
    pub initial_congestion_window: u64,
    pub max_pending_bytes: usize,
}

impl Http3Config {
    const MIN_CONN_SEND_WINDOW: u64 = 256 * 1024;
    const MAX_CONN_SEND_WINDOW: u64 = 4 * 1024 * 1024;
    const SEND_WINDOW_RAM_DIVISOR: usize = 8192;

    pub fn auto() -> Self {
        let hw = velda_core::hardware::global_hardware_topology();
        Self::from_hardware(hw.available_cores, hw.memory.total_bytes)
    }

    pub fn from_hardware(cores: usize, ram_bytes: usize) -> Self {
        const KB: usize = 1024;
        const MB: usize = 1024 * KB;
        const PACKET: u64 = 1472;

        let cores = cores.max(1);

        let conn_send_window = ((ram_bytes / Self::SEND_WINDOW_RAM_DIVISOR) as u64)
            .clamp(Self::MIN_CONN_SEND_WINDOW, Self::MAX_CONN_SEND_WINDOW);
        let stream_receive_window = ((ram_bytes / 16384) as u32).clamp(128 * 1024, 1024 * 1024);
        let conn_receive_window = ((ram_bytes / 4096) as u64).clamp(1024 * 1024, 8 * 1024 * 1024);
        let max_pending_bytes = (ram_bytes / 64).clamp(16 * MB, 128 * MB);
        let max_concurrent_streams = ((cores * 64) as u32).clamp(128, 512);
        let max_concurrent_uni_streams = (max_concurrent_streams / 8).clamp(16, 128);
        let max_body_size = (ram_bytes / 256).clamp(2 * MB, 32 * MB);
        let max_header_size = (ram_bytes / 131_072).clamp(16 * KB, 64 * KB);
        let max_qpack_table_capacity = (ram_bytes / MB).clamp(4096, 32768);
        let max_pending_handshakes = ((cores * 512) as u32).clamp(512, 16384);
        let initial_congestion_window =
            (((ram_bytes / (160 * MB)) as u64) * PACKET).clamp(20 * PACKET, 100 * PACKET);

        Self {
            max_body_size,
            max_header_size,
            idle_timeout_ms: 30_000,
            max_concurrent_streams,
            max_concurrent_uni_streams,
            max_qpack_table_capacity,
            max_pending_handshakes,
            stream_receive_window,
            conn_receive_window,
            conn_send_window,
            initial_congestion_window,
            max_pending_bytes,
        }
    }

    pub fn build_transport_config(&self) -> quinn_proto::TransportConfig {
        let mut transport = quinn_proto::TransportConfig::default();
        if let Ok(timeout) = quinn_proto::IdleTimeout::try_from(std::time::Duration::from_millis(
            self.idle_timeout_ms,
        )) {
            transport.max_idle_timeout(Some(timeout));
        }
        transport.max_concurrent_bidi_streams(quinn_proto::VarInt::from_u32(
            self.max_concurrent_streams,
        ));
        transport.max_concurrent_uni_streams(quinn_proto::VarInt::from_u32(
            self.max_concurrent_uni_streams,
        ));
        transport.stream_receive_window(quinn_proto::VarInt::from_u32(self.stream_receive_window));
        if let Ok(conn_win_varint) = quinn_proto::VarInt::try_from(self.conn_receive_window) {
            transport.receive_window(conn_win_varint);
        }
        transport.initial_rtt(std::time::Duration::from_millis(333));
        transport.send_window(self.conn_send_window);
        let mut cubic = quinn_proto::congestion::CubicConfig::default();
        cubic.initial_window(self.initial_congestion_window);
        transport.congestion_controller_factory(std::sync::Arc::new(cubic));
        transport.enable_segmentation_offload(true);
        transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_hardware() {
        const MB: usize = 1024 * 1024;
        const GB: usize = 1024 * MB;

        let auto = Http3Config::auto();
        assert!(auto.conn_send_window >= Http3Config::MIN_CONN_SEND_WINDOW);
        assert!(auto.conn_send_window <= Http3Config::MAX_CONN_SEND_WINDOW);

        let c256 = Http3Config::from_hardware(1, 256 * MB);
        let c8g = Http3Config::from_hardware(4, 8 * GB);
        let c128g = Http3Config::from_hardware(64, 128 * GB);

        assert_eq!(c256.conn_send_window, 256 * 1024);
        assert_eq!(c256.max_concurrent_streams, 128);
        assert_eq!(c8g.conn_send_window, 1024 * 1024);
        assert_eq!(c8g.stream_receive_window, 512 * 1024);
        assert_eq!(c8g.max_concurrent_streams, 256);
        assert_eq!(c128g.conn_send_window, 4 * 1024 * 1024);
        assert_eq!(c128g.max_concurrent_streams, 512);

        let _ = c8g.build_transport_config();
    }
}
