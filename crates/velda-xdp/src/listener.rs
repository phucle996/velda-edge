use std::sync::Arc;

use crate::bpf::{BpfSockMap, XdpProgStats, XdpProgramAttachment};
use crate::config::{XdpConfig, XdpEngineKind};
use crate::error::Result;
use crate::pool::XdpSlabArena;
use crate::probe::{InterfaceProfile, validate_xdp_config};
use crate::socket::XdpSocket;

#[derive(Debug)]
pub struct XdpListener {
    config: XdpConfig,
    profile: InterfaceProfile,
    arena: XdpSlabArena,
    attachment: Option<Arc<XdpProgramAttachment>>,
    sockmap: Option<Arc<BpfSockMap>>,
    xsk: Option<XdpSocket>,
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
            sockmap: None,
            xsk: None,
        })
    }

    pub fn bind_kernel(config: XdpConfig, shared_sockmap: Option<Arc<BpfSockMap>>) -> Result<Self> {
        let mut listener = Self::bind(config)?;
        match listener.config.engine_kind {
            XdpEngineKind::PassFilter => {
                let att = XdpProgramAttachment::attach_pass_filter(
                    &listener.config.interface,
                    listener.profile.ifindex,
                    listener.config.attach_mode,
                    &listener.config.drop_ipv4,
                )?;
                listener.attachment = Some(att);
            }
            XdpEngineKind::Sockmap => {
                let map = match shared_sockmap {
                    Some(existing) => existing,
                    None => BpfSockMap::create_kernel(65_536)?,
                };
                listener.sockmap = Some(map);
            }
            XdpEngineKind::AfXdp => {
                let att = XdpProgramAttachment::attach_af_xdp_redirect(
                    &listener.config.interface,
                    listener.profile.ifindex,
                    listener.config.attach_mode,
                    listener.profile.rx_queues.max(64),
                    listener.config.target_proto,
                    listener.config.target_port_be,
                )?;
                let xsk = XdpSocket::open(
                    listener.profile.ifindex,
                    &listener.config,
                    listener.arena.clone(),
                )?;
                if let Some(xsk_map) = att.xsk_map() {
                    xsk_map.set_socket(xsk.queue_id(), xsk.raw_fd())?;
                }
                listener.attachment = Some(att);
                listener.xsk = Some(xsk);
            }
        }
        Ok(listener)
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

    #[inline]
    pub fn attachment(&self) -> Option<&Arc<XdpProgramAttachment>> {
        self.attachment.as_ref()
    }

    #[inline]
    pub fn sockmap(&self) -> Option<&Arc<BpfSockMap>> {
        self.sockmap.as_ref()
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
