use std::sync::Arc;

use crate::bpf::{XdpProgStats, XdpProgramAttachment};
use crate::config::{XdpConfig, XdpEngineKind};
use crate::error::Result;
use crate::pool::XdpSlabArena;
use crate::probe::{InterfaceProfile, validate_xdp_config};
use crate::socket::XdpSocket;

#[derive(Debug)]
pub struct XdpListener {
    config: XdpConfig,
    profile: InterfaceProfile,
    arena: Option<XdpSlabArena>,
    attachment: Option<Arc<XdpProgramAttachment>>,
    xsk: Option<XdpSocket>,
}

impl XdpListener {
    pub fn bind(config: XdpConfig) -> Result<Self> {
        let profile = validate_xdp_config(&config)?;
        let arena = match config.engine_kind {
            XdpEngineKind::AfXdp => {
                let arena = XdpSlabArena::new(&config)?;
                tracing::info!(
                    interface = %config.interface,
                    queue_id = config.queue_id,
                    engine_kind = config.engine_kind.as_str(),
                    attach_mode = config.attach_mode.as_str(),
                    frame_count = config.frame_count,
                    "Bound XDP listener to hardware queue shard"
                );
                Some(arena)
            }
            XdpEngineKind::PassFilter => None,
        };

        Ok(Self {
            config,
            profile,
            arena,
            attachment: None,
            xsk: None,
        })
    }

    pub fn bind_kernel(config: XdpConfig) -> Result<Self> {
        let profile = validate_xdp_config(&config)?;
        match config.engine_kind {
            XdpEngineKind::PassFilter => {
                let att = XdpProgramAttachment::attach_pass_filter(
                    &config.interface,
                    profile.ifindex,
                    config.attach_mode,
                    &config.drop_ipv4,
                )?;
                Ok(Self {
                    config,
                    profile,
                    arena: None,
                    attachment: Some(att),
                    xsk: None,
                })
            }
            XdpEngineKind::AfXdp => {
                let arena = XdpSlabArena::new(&config)?;
                tracing::info!(
                    interface = %config.interface,
                    queue_id = config.queue_id,
                    engine_kind = config.engine_kind.as_str(),
                    attach_mode = config.attach_mode.as_str(),
                    frame_count = config.frame_count,
                    "Bound XDP listener to hardware queue shard"
                );
                let att = XdpProgramAttachment::attach_af_xdp_redirect(
                    &config.interface,
                    profile.ifindex,
                    config.attach_mode,
                    profile.rx_queues.max(64),
                    config.target_proto,
                    config.target_port_be,
                )?;
                let xsk = XdpSocket::open(profile.ifindex, &config, arena.clone())?;
                if let Some(xsk_map) = att.xsk_map() {
                    xsk_map.set_socket(xsk.queue_id(), xsk.raw_fd())?;
                }
                Ok(Self {
                    config,
                    profile,
                    arena: Some(arena),
                    attachment: Some(att),
                    xsk: Some(xsk),
                })
            }
        }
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
    pub fn arena(&self) -> Option<&XdpSlabArena> {
        self.arena.as_ref()
    }

    #[inline]
    pub fn attachment(&self) -> Option<&Arc<XdpProgramAttachment>> {
        self.attachment.as_ref()
    }

    #[inline]
    pub fn take_xsk(&mut self) -> Option<XdpSocket> {
        self.xsk.take()
    }

    pub fn stats(&self) -> XdpProgStats {
        self.attachment
            .as_ref()
            .map(|a| a.stats())
            .unwrap_or_default()
    }

    pub fn set_attachment(&mut self, attachment: Arc<XdpProgramAttachment>) {
        self.attachment = Some(attachment);
    }
}

impl Drop for XdpListener {
    fn drop(&mut self) {
        if let (Some(att), Some(xsk)) = (&self.attachment, &self.xsk)
            && let Some(xsk_map) = att.xsk_map()
        {
            let _ = xsk_map.delete_socket(xsk.queue_id());
        }
    }
}
