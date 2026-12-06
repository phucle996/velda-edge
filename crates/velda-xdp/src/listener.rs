use std::sync::Arc;

use crate::bpf::XdpProgramAttachment;
use crate::config::XdpConfig;
use crate::error::Result;
use crate::pool::XdpSlabArena;
use crate::probe::{InterfaceProfile, validate_xdp_config};

#[derive(Debug)]
pub struct XdpListener {
    config: XdpConfig,
    profile: InterfaceProfile,
    arena: XdpSlabArena,
    attachment: Option<Arc<XdpProgramAttachment>>,
}

impl XdpListener {
    pub fn bind(config: XdpConfig) -> Result<Self> {
        let profile = validate_xdp_config(&config)?;
        let arena = XdpSlabArena::new(&config)?;

        tracing::info!(
            interface = %config.interface,
            queue_id = config.queue_id,
            engine_kind = config.engine_kind.as_str(),
            attach_mode = config.attach_mode.as_str(),
            frame_count = config.frame_count,
            "Bound XDP listener to hardware queue shard"
        );

        Ok(Self {
            config,
            profile,
            arena,
            attachment: None,
        })
    }

    #[inline]
    pub fn profile(&self) -> &InterfaceProfile {
        &self.profile
    }

    #[inline]
    pub fn config(&self) -> &XdpConfig {
        &self.config
    }

    #[inline]
    pub fn arena(&self) -> &XdpSlabArena {
        &self.arena
    }

    pub fn set_attachment(&mut self, attachment: Arc<XdpProgramAttachment>) {
        self.attachment = Some(attachment);
    }
}
