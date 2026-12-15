use std::net::Ipv4Addr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum XdpEngineKind {
    PassFilter,
    #[default]
    AfXdp,
}

impl XdpEngineKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PassFilter => "pass_filter",
            Self::AfXdp => "af_xdp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum XdpAttachMode {
    #[default]
    Skb,
    Drv,
    Hw,
}

impl XdpAttachMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skb => "skb",
            Self::Drv => "drv",
            Self::Hw => "hw",
        }
    }

    pub const fn is_native(self) -> bool {
        matches!(self, Self::Drv | Self::Hw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum XdpZeroCopyMode {
    #[default]
    Copy,
    ZeroCopy,
    Auto,
}

impl XdpZeroCopyMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::ZeroCopy => "zero_copy",
            Self::Auto => "auto",
        }
    }
}

pub const DEFAULT_UMEM_FRAME_SIZE: usize = 4096;
pub const DEFAULT_XDP_HEADROOM: usize = 256;
pub const DEFAULT_XDP_HEADER_WORKSPACE: usize = 1792;
pub const DEFAULT_UMEM_FRAME_COUNT: u32 = 2048;
pub const DEFAULT_RX_RING_SIZE: u32 = 1024;
pub const DEFAULT_TX_RING_SIZE: u32 = 1024;
pub const DEFAULT_FILL_RING_SIZE: u32 = 2048;
pub const DEFAULT_COMPLETION_RING_SIZE: u32 = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XdpConfig {
    pub interface: String,
    pub queue_id: u32,
    pub engine_kind: XdpEngineKind,
    pub attach_mode: XdpAttachMode,
    pub frame_size: usize,
    pub frame_count: u32,
    pub headroom: usize,
    pub header_workspace: usize,
    pub rx_ring_size: u32,
    pub tx_ring_size: u32,
    pub fill_ring_size: u32,
    pub comp_ring_size: u32,
    pub zero_copy_mode: XdpZeroCopyMode,
    pub need_wakeup: bool,
    pub busy_poll_budget: u32,
    pub target_proto: u8,
    pub target_port_be: u16,
    pub drop_ipv4: Vec<Ipv4Addr>,
}

impl Default for XdpConfig {
    fn default() -> Self {
        Self {
            interface: "lo".to_string(),
            queue_id: 0,
            engine_kind: XdpEngineKind::AfXdp,
            attach_mode: XdpAttachMode::Skb,
            frame_size: DEFAULT_UMEM_FRAME_SIZE,
            frame_count: DEFAULT_UMEM_FRAME_COUNT,
            headroom: DEFAULT_XDP_HEADROOM,
            header_workspace: DEFAULT_XDP_HEADER_WORKSPACE,
            rx_ring_size: DEFAULT_RX_RING_SIZE,
            tx_ring_size: DEFAULT_TX_RING_SIZE,
            fill_ring_size: DEFAULT_FILL_RING_SIZE,
            comp_ring_size: DEFAULT_COMPLETION_RING_SIZE,
            zero_copy_mode: XdpZeroCopyMode::Copy,
            need_wakeup: true,
            busy_poll_budget: 0,
            target_proto: 17,
            target_port_be: 0,
            drop_ipv4: Vec::new(),
        }
    }
}

impl XdpConfig {
    pub fn new(interface: impl Into<String>, queue_id: u32) -> Self {
        Self {
            interface: interface.into(),
            queue_id,
            ..Default::default()
        }
    }

    pub fn with_engine_kind(mut self, kind: XdpEngineKind) -> Self {
        self.engine_kind = kind;
        self
    }

    pub fn with_attach_mode(mut self, mode: XdpAttachMode) -> Self {
        self.attach_mode = mode;
        self
    }

    pub fn with_zero_copy_mode(mut self, mode: XdpZeroCopyMode) -> Self {
        self.zero_copy_mode = mode;
        self
    }

    pub fn with_frame_count(mut self, count: u32) -> Self {
        self.frame_count = count.next_power_of_two();
        self
    }

    pub fn with_target(mut self, proto: u8, port_be: u16) -> Self {
        self.target_proto = proto;
        self.target_port_be = port_be;
        self
    }

    pub fn with_drop_ipv4(mut self, ips: Vec<Ipv4Addr>) -> Self {
        self.drop_ipv4 = ips;
        self
    }
}
