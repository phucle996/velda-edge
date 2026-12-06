use velda_core::StreamingMode;

pub const BASELINE_RDMA_CREDITS: u32 = 128;
pub const DEFAULT_RDMA_CREDITS: u32 = 256;
pub const HIGH_THROUGHPUT_RDMA_CREDITS: u32 = 512;
pub const PEAK_RDMA_CREDITS: u32 = 1024;
pub const DEFAULT_RDMA_SLOT_SIZE: usize = 65536;

#[derive(Debug, Clone)]
pub struct RdmaConfig {
    pub device_name: Option<String>,
    pub port: u8,
    pub gid_index: u8,
    pub max_send_wr: u32,
    pub max_recv_wr: u32,
    pub max_sge: u32,
    pub cq_size: u32,
    pub initial_credits: u32,
    pub poll_spin_count: u32,
    pub rnr_retry: u8,
    pub timeout_ms: u64,
    pub force_mock: bool,
}

impl Default for RdmaConfig {
    fn default() -> Self {
        Self {
            device_name: None,
            port: 1,
            gid_index: 0,
            max_send_wr: DEFAULT_RDMA_CREDITS,
            max_recv_wr: DEFAULT_RDMA_CREDITS,
            max_sge: 4,
            cq_size: DEFAULT_RDMA_CREDITS * 2,
            initial_credits: DEFAULT_RDMA_CREDITS,
            poll_spin_count: 32,
            rnr_retry: 7,
            timeout_ms: 5000,
            force_mock: false,
        }
    }
}

impl RdmaConfig {
    pub fn mock() -> Self {
        Self {
            force_mock: true,
            ..Default::default()
        }
    }

    pub fn for_streaming(mode: StreamingMode, max_body_size: Option<usize>) -> Self {
        let credits = if !mode.is_streaming_enabled() {
            let body = max_body_size.unwrap_or(256 * 1024);
            (body.div_ceil(DEFAULT_RDMA_SLOT_SIZE).max(8) as u32).min(DEFAULT_RDMA_CREDITS)
        } else if mode.is_client_streaming() && !mode.is_server_streaming() {
            let budget = max_body_size.unwrap_or(2 * 1024 * 1024);
            (budget.div_ceil(DEFAULT_RDMA_SLOT_SIZE).max(16) as u32)
                .clamp(BASELINE_RDMA_CREDITS, DEFAULT_RDMA_CREDITS)
        } else {
            DEFAULT_RDMA_CREDITS
        };

        Self::with_credits(credits)
    }

    pub fn baseline() -> Self {
        Self::with_credits(BASELINE_RDMA_CREDITS)
    }

    pub fn high_throughput() -> Self {
        Self::with_credits(HIGH_THROUGHPUT_RDMA_CREDITS)
    }

    pub fn peak() -> Self {
        Self::with_credits(PEAK_RDMA_CREDITS)
    }

    fn with_credits(credits: u32) -> Self {
        Self {
            initial_credits: credits,
            max_send_wr: credits,
            max_recv_wr: credits,
            cq_size: credits * 2,
            ..Default::default()
        }
    }
}
